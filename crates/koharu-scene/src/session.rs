use std::{collections::BTreeMap, path::Path, sync::Arc};

use bytes::Bytes;

use crate::{
    Cause, Change, Error, Event, HistoryEntry, Kind, Note, Patch, ProjectId, Result, Revision,
    Snapshot, Step,
    history::{self, Steps, StoredRecord},
    patch::{Operation, apply_operations},
    state::{State, StoredState},
};

/// One open project and its history.
///
/// Every successful commit publishes a complete scene snapshot and one history record: who
/// made it and why, how it joins the undo steps, and its operations. Opening replays the
/// records, so undo, redo, restore and revert reach back past a restart, as far as the
/// history goes.
///
/// Fork (chapter history, phase 1): upstream keeps its undo commands in memory only, as UI
/// history outside the durable project format.
pub struct Session {
    storage: koharu_storage::Session,
    current: Snapshot,
    /// Each recorded revision's inverse operations, applied newest first to take it back.
    inverses: BTreeMap<Revision, Arc<[Operation]>>,
    entries: Vec<HistoryEntry>,
    steps: Steps,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Session")
            .field("project", &self.project_id())
            .field("revision", &self.current.revision())
            .field("recorded", &self.inverses.len())
            .finish_non_exhaustive()
    }
}

impl Session {
    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display()))]
    pub async fn create(path: impl AsRef<Path>) -> Result<Self> {
        let document = koharu_storage::DocumentId::new();
        let state = State::empty(document);
        let storage = koharu_storage::Session::create(
            path,
            document,
            Bytes::from(encode_checkpoint(&state)?),
        )
        .await?;
        Self::assemble(storage, state).await
    }

    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display()))]
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let storage = koharu_storage::Session::open(path).await?;
        Self::recover(storage).await
    }

    pub async fn memory() -> Result<Self> {
        let document = koharu_storage::DocumentId::new();
        let state = State::empty(document);
        let storage =
            koharu_storage::Session::memory(document, Bytes::from(encode_checkpoint(&state)?))
                .await?;
        Self::assemble(storage, state).await
    }

    #[must_use]
    pub fn project_id(&self) -> ProjectId {
        ProjectId(self.current.state.document)
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        self.current.clone()
    }

    // Fork (chapter history): upstream's `commit` takes only the patch, and its undo and redo
    // live in the app. Port upstream's changes to them here and in `history.rs`.
    /// Commits `patch` as `cause`'s work, joining the undo steps as `step` says.
    pub async fn commit(&mut self, patch: Patch, cause: &Cause, step: Step) -> Result<Commit> {
        self.record(patch, cause, Kind::Edit(step)).await
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.steps.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.steps.redo.is_empty()
    }

    /// Takes back the newest undo step.
    pub async fn undo(&mut self, cause: &Cause) -> Result<Commit> {
        let step = self
            .steps
            .undo
            .last()
            .cloned()
            .ok_or_else(|| Error::invalid("nothing to undo"))?;
        self.take_back(step.clone(), cause, Kind::Undo(step)).await
    }

    /// Takes back the newest undo.
    pub async fn redo(&mut self, cause: &Cause) -> Result<Commit> {
        let step = self
            .steps
            .redo
            .last()
            .cloned()
            .ok_or_else(|| Error::invalid("nothing to redo"))?;
        self.take_back(step.clone(), cause, Kind::Redo(step)).await
    }

    /// Takes back commits that never became an undo step, such as the release before a write
    /// that failed. Nothing is left to redo.
    pub async fn rollback(&mut self, revisions: Vec<Revision>, cause: &Cause) -> Result<Commit> {
        self.take_back(revisions.clone(), cause, Kind::Rollback(revisions))
            .await
    }

    /// Takes back earlier commits, newest first, as one new undo step: one history entry can be
    /// several commits, such as a tool call's release and write. Fails with a patch conflict
    /// when a later commit changed what they changed.
    pub async fn revert(&mut self, revisions: Vec<Revision>, cause: &Cause) -> Result<Commit> {
        self.take_back(revisions.clone(), cause, Kind::Revert(revisions))
            .await
    }

    /// Brings the project back to its state at `revision`, as one new undo step.
    pub async fn restore_to(&mut self, revision: Revision, cause: &Cause) -> Result<Commit> {
        let revisions = self.since(revision)?;
        self.take_back(revisions, cause, Kind::Restore(revision))
            .await
    }

    /// The project as it was at `revision`.
    pub fn snapshot_at(&self, revision: Revision) -> Result<Snapshot> {
        let mut snapshots = self.snapshots_at(&[revision])?;
        Ok(snapshots.remove(0))
    }

    /// The project as it was at each of `revisions`, in the order given, from one walk back
    /// from the head: a history read needs the state at every entry's edges, and a walk per
    /// revision would apply the newest inverses again for each.
    pub fn snapshots_at(&self, revisions: &[Revision]) -> Result<Vec<Snapshot>> {
        for revision in revisions {
            self.since(*revision)?;
        }
        let mut wanted = revisions.to_vec();
        wanted.sort_unstable_by(|left, right| right.cmp(left));
        wanted.dedup();
        let mut state = (*self.current.state).clone();
        let mut walk = self.inverses.iter().rev().peekable();
        let mut found = BTreeMap::new();
        for revision in wanted {
            while let Some((_, inverse)) = walk.next_if(|(recorded, _)| **recorded > revision) {
                for operation in inverse.iter() {
                    operation.apply(&mut state)?;
                }
            }
            let mut past = state.clone();
            past.revision = revision;
            // As `Snapshot::preview` does: the payload is never saved from here.
            let storage = self.current.storage.update(
                revision,
                self.current.storage.payload().clone(),
                past.referenced_blobs(),
                [],
            )?;
            found.insert(revision, Snapshot::new(Arc::new(past), storage)?);
        }
        Ok(revisions
            .iter()
            .map(|revision| found[revision].clone())
            .collect())
    }

    /// The history, oldest first. It ends at the current revision.
    #[must_use]
    pub fn history(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// The oldest revision the history reaches back to.
    #[must_use]
    pub fn history_start(&self) -> Revision {
        self.inverses
            .keys()
            .next()
            .map_or(self.current.revision(), |first| {
                Revision::new(first.get() - 1)
            })
    }

    /// Adds `note` to the history at the current revision.
    pub async fn note(&mut self, note: Note) -> Result<()> {
        let time = history::now();
        let record = StoredRecord::Note {
            time,
            note: note.clone(),
        };
        self.storage
            .append_note(Bytes::from(revision::to_vec(&record)?))
            .await?;
        self.entries.push(HistoryEntry {
            revision: self.current.revision(),
            time,
            event: Event::Note(note),
        });
        Ok(())
    }

    pub async fn collect_garbage(&self) -> Result<koharu_storage::GcReport> {
        self.storage.collect_garbage().await.map_err(Into::into)
    }

    #[tracing::instrument(level = "info", skip_all, fields(project = %self.project_id(), base = %patch.base_revision))]
    async fn record(&mut self, patch: Patch, cause: &Cause, kind: Kind) -> Result<Commit> {
        if patch.project != self.current.state.document {
            return Err(Error::invalid("patch belongs to another project"));
        }
        if patch.base_revision != self.current.revision()
            || !Arc::ptr_eq(&patch.base_state, &self.current.state)
        {
            return Err(Error::Storage(koharu_storage::Error::RevisionConflict {
                current: self.current.revision(),
                proposed: patch.base_revision,
            }));
        }
        if patch.is_empty() {
            return Ok(Commit {
                revision: self.current.revision(),
                changes: Change::empty(self.current.revision()),
                snapshot: self.current.clone(),
            });
        }

        let next_revision = self
            .current
            .revision()
            .next()
            .ok_or_else(|| Error::invalid("project revision overflow"))?;
        let mut state = (*patch.state).clone();
        state.revision = next_revision;
        let proposed = self.current.storage.update(
            next_revision,
            Bytes::from(encode_checkpoint(&state)?),
            state.referenced_blobs(),
            patch.attachments.iter().cloned(),
        )?;
        let time = history::now();
        let record = StoredRecord::Commit {
            time,
            cause: cause.clone(),
            kind: kind.clone(),
            producer: patch.producer.clone(),
            label: patch.label.as_deref().map(str::to_owned),
            operations: patch.operations.to_vec(),
        };
        let entry = koharu_storage::Entry {
            payload: Bytes::from(revision::to_vec(&record)?),
            blobs: history::blob_refs(&patch.operations),
        };
        let stored = self.storage.save(&proposed, entry).await?;

        let changes =
            Change::from_operations(patch.base_revision, next_revision, &patch.operations);
        self.remember(
            next_revision,
            time,
            Arc::new(cause.clone()),
            kind,
            patch.producer.clone(),
            patch.label.clone(),
            &patch.operations,
        );

        let snapshot = Snapshot::new(Arc::new(state), stored)?;
        self.current = snapshot.clone();
        Ok(Commit {
            revision: next_revision,
            changes,
            snapshot,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn remember(
        &mut self,
        revision: Revision,
        time: u64,
        cause: Arc<Cause>,
        kind: Kind,
        producer: Option<crate::ProducerId>,
        label: Option<Arc<str>>,
        operations: &[Operation],
    ) {
        let inverse = operations
            .iter()
            .rev()
            .map(Operation::reversed)
            .collect::<Vec<_>>();
        self.inverses.insert(revision, inverse.into());
        let inverses = &self.inverses;
        self.steps
            .track(revision, &kind, |earlier| inverses.contains_key(&earlier));
        self.entries.push(HistoryEntry {
            revision,
            time,
            event: Event::Commit {
                cause,
                kind,
                producer,
                label,
                change: Change::from_operations(
                    Revision::new(revision.get() - 1),
                    revision,
                    operations,
                ),
            },
        });
    }

    /// Every recorded revision after `revision`, which the history must reach.
    fn since(&self, revision: Revision) -> Result<Vec<Revision>> {
        if revision < self.history_start() || revision > self.current.revision() {
            return Err(Error::invalid(format!(
                "revision {revision} is outside this project's history"
            )));
        }
        Ok(self
            .inverses
            .range(Revision::new(revision.get() + 1)..)
            .map(|(revision, _)| *revision)
            .collect())
    }

    fn inverse_of(&self, revisions: &[Revision]) -> Result<Vec<Operation>> {
        let mut revisions = revisions.to_vec();
        revisions.sort_unstable_by(|left, right| right.cmp(left));
        revisions.dedup();
        let mut operations = Vec::new();
        for revision in &revisions {
            let inverse = self.inverses.get(revision).ok_or_else(|| {
                Error::invalid(format!(
                    "revision {revision} is not in this project's history"
                ))
            })?;
            operations.extend(inverse.iter().cloned());
        }
        Ok(operations)
    }

    async fn take_back(
        &mut self,
        revisions: Vec<Revision>,
        cause: &Cause,
        kind: Kind,
    ) -> Result<Commit> {
        if revisions.is_empty() {
            return Err(Error::invalid("nothing to take back"));
        }
        let operations = self.inverse_of(&revisions)?;
        let state = apply_operations(&self.current.state, &operations)?;
        let label: Arc<str> = if revisions.len() == 1 {
            format!("Undo revision {}", revisions[0]).into()
        } else {
            format!("Undo {} revisions", revisions.len()).into()
        };
        let patch = Patch::new(
            &self.current,
            state,
            Vec::new(),
            operations,
            Vec::new(),
            Some(label),
        )?;
        self.record(patch, cause, kind).await
    }

    async fn assemble(storage: koharu_storage::Session, state: State) -> Result<Self> {
        let stored = storage.load().await?;
        let current = Snapshot::new(Arc::new(state), stored)?;
        Ok(Self {
            storage,
            current,
            inverses: BTreeMap::new(),
            entries: Vec::new(),
            steps: Steps::default(),
        })
    }

    async fn recover(storage: koharu_storage::Session) -> Result<Self> {
        let stored = storage.load().await?;
        let checkpoint: StoredState = revision::from_slice(stored.payload())?;
        let state = State::from_checkpoint(stored.document_id(), stored.revision(), checkpoint)?;
        state.validate()?;
        let current = Snapshot::new(Arc::new(state), stored)?;
        let records = storage.history().await?;
        let mut session = Self {
            storage,
            current,
            inverses: BTreeMap::new(),
            entries: Vec::new(),
            steps: Steps::default(),
        };
        session.replay(records);
        Ok(session)
    }

    /// Rebuilds the inverses, the entries and the undo steps from the journal. A record this
    /// build can't read starts the history after it, rather than making the project unopenable.
    fn replay(&mut self, records: Vec<koharu_storage::Record>) {
        for record in records {
            let decoded = match revision::from_slice::<StoredRecord>(&record.payload) {
                Ok(decoded) => decoded,
                Err(error) => {
                    tracing::warn!(revision = %record.revision, %error, "unreadable history record; the history starts after it");
                    self.inverses.clear();
                    self.entries.clear();
                    self.steps = Steps::default();
                    continue;
                }
            };
            match (record.kind, decoded) {
                (
                    koharu_storage::RecordKind::Commit,
                    StoredRecord::Commit {
                        time,
                        cause,
                        kind,
                        producer,
                        label,
                        operations,
                    },
                ) => self.remember(
                    record.revision,
                    time,
                    Arc::new(cause),
                    kind,
                    producer,
                    label.map(Into::into),
                    &operations,
                ),
                (koharu_storage::RecordKind::Note, StoredRecord::Note { time, note }) => {
                    self.entries.push(HistoryEntry {
                        revision: record.revision,
                        time,
                        event: Event::Note(note),
                    });
                }
                _ => {
                    tracing::warn!(revision = %record.revision, "history record of the wrong kind; the history starts after it");
                    self.inverses.clear();
                    self.entries.clear();
                    self.steps = Steps::default();
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub revision: crate::Revision,
    pub changes: Change,
    pub snapshot: Snapshot,
}

fn encode_checkpoint(state: &State) -> Result<Vec<u8>> {
    revision::to_vec(&state.to_checkpoint()).map_err(Into::into)
}
