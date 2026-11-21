use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use bytes::Bytes;
use fs4::FileExt;
use parking_lot::RwLock;
use tempfile::TempDir;
use tokio::sync::Mutex;

use crate::{
    BlobId, Blobs, DocumentId, Error, Result, Revision,
    blobs::BlobStore,
    format::{self, Slot, StoredState},
    journal::{Entry, Journal, Record, StoredRecord},
};

#[derive(Clone, Debug)]
struct Head {
    slot: Slot,
    stored: Arc<StoredState>,
}

struct Inner {
    root: PathBuf,
    blobs: Arc<BlobStore>,
    head: RwLock<Head>,
    // Fork (chapter history): written only under `writer`.
    journal: parking_lot::Mutex<Journal>,
    writer: Mutex<()>,
}

/// One open project. Clones share the same writer lock and durable head.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let head = self.inner.head.read();
        formatter
            .debug_struct("Session")
            .field("document", &head.stored.document)
            .field("revision", &head.stored.revision)
            .field("root", &self.inner.root)
            .finish_non_exhaustive()
    }
}

/// One immutable serialized scene state and its complete blob closure.
#[derive(Clone, Debug)]
pub struct State {
    document: DocumentId,
    revision: Revision,
    payload: Bytes,
    blobs: Blobs,
}

impl State {
    #[must_use]
    pub const fn document_id(&self) -> DocumentId {
        self.document
    }

    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    #[must_use]
    pub fn payload(&self) -> &Bytes {
        &self.payload
    }

    #[must_use]
    pub const fn blobs(&self) -> &Blobs {
        &self.blobs
    }

    /// Builds another immutable state while retaining still-referenced pending
    /// content from this state. `available` contains bytes already produced by
    /// the edit; storage determines which of them actually need publication.
    pub fn update(
        &self,
        revision: Revision,
        payload: Bytes,
        referenced: impl IntoIterator<Item = BlobId>,
        available: impl IntoIterator<Item = (BlobId, Bytes)>,
    ) -> Result<Self> {
        let referenced = referenced.into_iter().collect::<BTreeSet<_>>();
        let blobs = self.blobs.derive(referenced, available)?;
        Ok(Self {
            document: self.document,
            revision,
            payload,
            blobs,
        })
    }
}

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct GcReport {
    pub blobs: usize,
    pub bytes: u64,
}

impl Session {
    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display(), document = %document))]
    pub async fn create(
        path: impl AsRef<Path>,
        document: DocumentId,
        payload: Bytes,
    ) -> Result<Self> {
        let path = path.as_ref().to_owned();
        tokio::task::spawn_blocking(move || create_project(path, document, payload, None))
            .await
            .context("project creation task failed")?
    }

    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display()))]
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_owned();
        tokio::task::spawn_blocking(move || open_project(path, None))
            .await
            .context("project open task failed")?
    }

    pub async fn memory(document: DocumentId, payload: Bytes) -> Result<Self> {
        tokio::task::spawn_blocking(move || {
            let temporary = tempfile::tempdir()?;
            create_project(
                temporary.path().to_owned(),
                document,
                payload,
                Some(temporary),
            )
        })
        .await
        .context("temporary project creation task failed")?
    }

    #[must_use]
    pub fn document_id(&self) -> DocumentId {
        self.inner.head.read().stored.document
    }

    #[must_use]
    pub fn revision(&self) -> Revision {
        self.inner.head.read().stored.revision
    }

    pub async fn load(&self) -> Result<State> {
        let stored = self.inner.head.read().stored.clone();
        let referenced = stored.blobs.iter().copied().collect();
        let blobs = self.inner.blobs.durable_scope(referenced)?;
        Ok(State {
            document: stored.document,
            revision: stored.revision,
            payload: Bytes::from(stored.payload.clone()),
            blobs,
        })
    }

    // Fork (chapter history): `save` takes the history record, written before its slot.
    /// Publishes all missing blob contents, then `entry` as the state's history record, then
    /// the complete state. The returned state has a durable blob scope and drops pending byte
    /// owners. `entry`'s blobs must be on disk or in `state`.
    #[tracing::instrument(level = "info", skip_all, fields(document = %state.document, revision = %state.revision))]
    pub async fn save(&self, state: &State, entry: Entry) -> Result<State> {
        if state.document != self.document_id() {
            return Err(Error::DocumentMismatch {
                state: state.document,
                session: self.document_id(),
            });
        }
        if !state.blobs.belongs_to(&self.inner.blobs) {
            return Err(Error::invalid("state blobs belong to another session"));
        }

        let _writer = self.inner.writer.lock().await;
        let current = self.inner.head.read().clone();
        if state.revision <= current.stored.revision {
            return Err(Error::RevisionConflict {
                current: current.stored.revision,
                proposed: state.revision,
            });
        }

        let inner = self.inner.clone();
        let blobs = state.blobs.clone();
        let document = state.document;
        let revision = state.revision;
        let payload = state.payload.clone();
        let slot = current.slot.other();
        let stored = tokio::task::spawn_blocking(move || {
            inner.blobs.persist(&blobs)?;
            let record = StoredRecord {
                revision,
                commit: true,
                blobs: entry.blobs.into_iter().collect(),
                payload: entry.payload.to_vec(),
            };
            let mut journal = inner.journal.lock();
            let end = journal.append(&record)?;
            let stored = StoredState {
                document,
                revision,
                blobs: blobs.ids().collect(),
                payload: payload.to_vec(),
            };
            format::save(&inner.root, slot, &stored)?;
            journal.accept(end, &record);
            Ok::<_, Error>(stored)
        })
        .await
        .context("project save task failed")??;

        self.inner.head.write().clone_from(&Head {
            slot,
            stored: Arc::new(stored),
        });
        let durable = self
            .inner
            .blobs
            .scope(state.blobs.ids().collect(), BTreeMap::new())?;
        Ok(State {
            document,
            revision,
            payload: state.payload.clone(),
            blobs: durable,
        })
    }

    // Fork (chapter history): notes, the records, and leases on the blobs they restore.
    /// Adds a history record that isn't a commit, at the head revision.
    pub async fn append_note(&self, payload: Bytes) -> Result<()> {
        let _writer = self.inner.writer.lock().await;
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let record = StoredRecord {
                revision: inner.head.read().stored.revision,
                commit: false,
                blobs: Vec::new(),
                payload: payload.to_vec(),
            };
            let mut journal = inner.journal.lock();
            let end = journal.append(&record)?;
            journal.accept(end, &record);
            Ok(())
        })
        .await
        .context("history note task failed")?
    }

    /// The project's history records, oldest first. They end at the head revision.
    pub async fn history(&self) -> Result<Vec<Record>> {
        let _writer = self.inner.writer.lock().await;
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || inner.journal.lock().read())
            .await
            .context("history read task failed")?
    }

    /// A lease on blobs already on disk, such as those an undoable revision restores.
    pub fn retain(&self, ids: BTreeSet<BlobId>) -> Result<Blobs> {
        self.inner.blobs.durable_scope(ids)
    }

    #[tracing::instrument(level = "info", skip_all)]
    pub async fn collect_garbage(&self) -> Result<GcReport> {
        let _writer = self.inner.writer.lock().await;
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            // Fork (chapter history): garbage collection keeps every record's blobs.
            let mut saved = inner.journal.lock().blobs().clone();
            for slot in [Slot::A, Slot::B] {
                if let Ok(Some(state)) = format::load(&inner.root, slot) {
                    saved.extend(state.blobs);
                }
            }
            let (blobs, bytes) = inner.blobs.collect(saved)?;
            Ok::<_, Error>(GcReport { blobs, bytes })
        })
        .await
        .context("storage garbage collection task failed")?
    }
}

fn create_project(
    root: PathBuf,
    document: DocumentId,
    payload: Bytes,
    temporary: Option<TempDir>,
) -> Result<Session> {
    fs::create_dir_all(root.join("blobs"))?;
    if format::path(&root, Slot::A).try_exists()? || format::path(&root, Slot::B).try_exists()? {
        return Err(Error::invalid("project already contains a state"));
    }
    let lock = lock_project(&root)?;
    let stored = StoredState {
        document,
        revision: Revision::ZERO,
        blobs: Vec::new(),
        payload: payload.to_vec(),
    };
    format::save(&root, Slot::A, &stored)?;
    // Fork (chapter history): a new project starts an empty history.
    let journal = Journal::create(&root, document)?;
    Ok(Session {
        inner: Arc::new(Inner {
            blobs: Arc::new(BlobStore::new(root.clone(), lock, temporary)),
            root,
            head: RwLock::new(Head {
                slot: Slot::A,
                stored: Arc::new(stored),
            }),
            journal: parking_lot::Mutex::new(journal),
            writer: Mutex::new(()),
        }),
    })
}

fn open_project(root: PathBuf, temporary: Option<TempDir>) -> Result<Session> {
    if !root.is_dir() {
        return Err(Error::NotAProject);
    }
    let lock = lock_project(&root)?;
    let store = Arc::new(BlobStore::new(root.clone(), lock, temporary));
    let mut candidates = Vec::new();
    let mut first_error = None;
    for slot in [Slot::A, Slot::B] {
        match format::load(&root, slot) {
            Ok(Some(state)) => candidates.push((slot, state)),
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    candidates.sort_by_key(|(_, state)| std::cmp::Reverse(state.revision));
    let mut selected = None;
    for (slot, state) in candidates {
        let ids = state.blobs.iter().copied().collect();
        if store.verify_references(&ids).is_ok() {
            selected = Some((slot, state));
            break;
        }
    }
    let (slot, stored) = selected.ok_or_else(|| first_error.unwrap_or(Error::NotAProject))?;
    // Fork (chapter history): the history, trimmed to what the slots and blobs still back.
    let journal = Journal::open(&root, stored.document, stored.revision, |id| {
        store.contains_on_disk(id)
    })?;
    Ok(Session {
        inner: Arc::new(Inner {
            root,
            blobs: store,
            head: RwLock::new(Head {
                slot,
                stored: Arc::new(stored),
            }),
            journal: parking_lot::Mutex::new(journal),
            writer: Mutex::new(()),
        }),
    })
}

fn lock_project(root: &Path) -> Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("project.lock"))?;
    FileExt::try_lock(&lock).map_err(|error| match error {
        fs4::TryLockError::WouldBlock => Error::Locked,
        fs4::TryLockError::Error(error) => Error::Io(error),
    })?;
    Ok(lock)
}
