//! A project's history: one append-only record per committed revision, plus notes, beside the
//! two state slots. Storage owns the records' order, integrity and blob references; what a
//! record's payload means belongs to the scene.
//!
//! Fork (chapter history, phase 1): upstream keeps no durable history, only the two slots.
//!
//! Invariant: the records end at the head revision. A commit's record is appended before its
//! slot is published, and it counts only once the slot is: a failed publish leaves a stray
//! record past `end`, which the next append overwrites. Opening drops what the slots don't
//! back (a crash between the two writes, or a fallback to the older slot) and anything that
//! no longer connects to the head.

use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

use bytes::Bytes;
use revision::revisioned;

use crate::{BlobId, DocumentId, Result, Revision, durability};

const FILENAME: &str = "history.khrlog";
const MAGIC: &[u8; 8] = b"KHRHIST\0";
const VERSION: u32 = 1;
const HEADER_BYTES: usize = 8 + 4 + 16;
const RECORD_HEADER_BYTES: usize = 8 + 32;
const MAX_RECORD_BYTES: usize = 512 * 1024 * 1024;

#[revisioned(revision = 1)]
#[derive(Clone, Debug)]
pub(crate) struct StoredRecord {
    pub(crate) revision: Revision,
    pub(crate) commit: bool,
    pub(crate) blobs: Vec<BlobId>,
    pub(crate) payload: Vec<u8>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RecordKind {
    /// Written with the slot of `revision`.
    Commit,
    /// Written while `revision` was the head, such as the end of a run.
    Note,
}

/// What the scene writes as one record.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub payload: Bytes,
    /// The blobs undoing this record restores. Garbage collection keeps them while the record
    /// lasts, and opening drops the record, and everything older, once one is gone.
    pub blobs: BTreeSet<BlobId>,
}

/// One history record, as the scene wrote it.
#[derive(Clone, Debug)]
pub struct Record {
    pub revision: Revision,
    pub kind: RecordKind,
    pub payload: Bytes,
}

pub(crate) struct Journal {
    path: PathBuf,
    document: DocumentId,
    file: File,
    /// The end of the records the slots back.
    end: u64,
    /// Every blob a kept record references, so garbage collection keeps them.
    blobs: BTreeSet<BlobId>,
}

impl Journal {
    pub(crate) fn create(root: &Path, document: DocumentId) -> Result<Self> {
        let path = root.join(FILENAME);
        durability::publish(&path, &header(document))?;
        Self::attach(path, document, BTreeSet::new())
    }

    /// Opens the journal of a project whose head is `head`, repairing it to the records that
    /// connect to the head and whose blobs still exist.
    pub(crate) fn open(
        root: &Path,
        document: DocumentId,
        head: Revision,
        exists: impl Fn(BlobId) -> Result<bool>,
    ) -> Result<Self> {
        let path = root.join(FILENAME);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let (mut records, consumed) = bytes
            .as_deref()
            .and_then(|bytes| parse(bytes, document))
            .unwrap_or_default();
        let read = records.len();
        records.retain(|record| record.revision <= head);
        let start = connected_start(&records, head, exists)?;
        let records = records.split_off(start);

        let intact = bytes
            .as_deref()
            .is_some_and(|bytes| consumed == bytes.len() && records.len() == read);
        if !intact {
            if bytes.is_some() {
                tracing::warn!(
                    kept = records.len(),
                    read,
                    "project history repaired to the records the head revision backs"
                );
            }
            let mut encoded = header(document);
            for record in &records {
                encoded.extend(encode(record)?);
            }
            // Removing and renaming isn't atomic on every platform; a crash in between loses
            // the history, never the state.
            durability::publish(&path, &encoded)?;
        }
        let blobs = records
            .iter()
            .flat_map(|record| record.blobs.iter().copied())
            .collect();
        Self::attach(path, document, blobs)
    }

    fn attach(path: PathBuf, document: DocumentId, blobs: BTreeSet<BlobId>) -> Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        let end = file.metadata()?.len();
        Ok(Self {
            path,
            document,
            file,
            end,
            blobs,
        })
    }

    /// Writes `record` after the backed records and returns its end. It counts once
    /// [`Journal::accept`] gets that end.
    pub(crate) fn append(&mut self, record: &StoredRecord) -> Result<u64> {
        let bytes = encode(record)?;
        self.file.set_len(self.end)?;
        self.file.seek(SeekFrom::Start(self.end))?;
        self.file.write_all(&bytes)?;
        self.file.sync_data()?;
        Ok(self.end + bytes.len() as u64)
    }

    pub(crate) fn accept(&mut self, end: u64, record: &StoredRecord) {
        self.end = end;
        self.blobs.extend(record.blobs.iter().copied());
    }

    pub(crate) fn blobs(&self) -> &BTreeSet<BlobId> {
        &self.blobs
    }

    pub(crate) fn read(&self) -> Result<Vec<Record>> {
        let bytes = std::fs::read(&self.path)?;
        let end = usize::try_from(self.end)
            .map_err(|_| crate::Error::invalid("history length does not fit this platform"))?;
        let bytes = bytes.get(..end).unwrap_or(&bytes);
        let (records, _) = parse(bytes, self.document)
            .ok_or_else(|| crate::Error::invalid("history header changed while open"))?;
        Ok(records
            .into_iter()
            .map(|record| Record {
                revision: record.revision,
                kind: if record.commit {
                    RecordKind::Commit
                } else {
                    RecordKind::Note
                },
                payload: Bytes::from(record.payload),
            })
            .collect())
    }
}

/// Where the records that connect to `head` begin: walking back from the newest, each commit
/// must be one revision older than the last, each note must sit at the head it was written at,
/// and every commit's blobs must still exist (undoing it needs them).
fn connected_start(
    records: &[StoredRecord],
    head: Revision,
    exists: impl Fn(BlobId) -> Result<bool>,
) -> Result<usize> {
    let mut expected = head;
    for (index, record) in records.iter().enumerate().rev() {
        if record.revision != expected {
            return Ok(index + 1);
        }
        if record.commit {
            for blob in &record.blobs {
                if !exists(*blob)? {
                    return Ok(index + 1);
                }
            }
            let Some(previous) = expected.get().checked_sub(1) else {
                return Ok(index + 1);
            };
            expected = Revision::new(previous);
        }
    }
    Ok(0)
}

fn header(document: DocumentId) -> Vec<u8> {
    let mut header = Vec::with_capacity(HEADER_BYTES);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&VERSION.to_le_bytes());
    header.extend_from_slice(document.as_uuid().as_bytes());
    header
}

fn encode(record: &StoredRecord) -> Result<Vec<u8>> {
    let body = revision::to_vec(record)?;
    if body.len() > MAX_RECORD_BYTES {
        return Err(crate::Error::invalid(
            "history record exceeds the maximum encoded size",
        ));
    }
    let mut encoded = Vec::with_capacity(RECORD_HEADER_BYTES + body.len());
    encoded.extend_from_slice(&(body.len() as u64).to_le_bytes());
    encoded.extend_from_slice(blake3::hash(&body).as_bytes());
    encoded.extend_from_slice(&body);
    Ok(encoded)
}

/// The valid records, in order, up to the first torn or corrupt one, and the length they
/// span. `None` for a file of another document or format.
fn parse(bytes: &[u8], document: DocumentId) -> Option<(Vec<StoredRecord>, usize)> {
    if bytes.len() < HEADER_BYTES || header(document) != bytes[..HEADER_BYTES] {
        return None;
    }
    let mut records = Vec::new();
    let mut rest = &bytes[HEADER_BYTES..];
    while rest.len() >= RECORD_HEADER_BYTES {
        let length = u64::from_le_bytes(rest[..8].try_into().expect("fixed header range"));
        let Ok(length) = usize::try_from(length) else {
            break;
        };
        if length > MAX_RECORD_BYTES || rest.len() < RECORD_HEADER_BYTES + length {
            break;
        }
        let body = &rest[RECORD_HEADER_BYTES..RECORD_HEADER_BYTES + length];
        if blake3::hash(body).as_bytes() != &rest[8..RECORD_HEADER_BYTES] {
            break;
        }
        let Ok(record) = revision::from_slice::<StoredRecord>(body) else {
            break;
        };
        records.push(record);
        rest = &rest[RECORD_HEADER_BYTES + length..];
    }
    Some((records, bytes.len() - rest.len()))
}
