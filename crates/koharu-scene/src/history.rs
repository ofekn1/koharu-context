//! What a project's history records: who made each commit and why, how it groups into undo
//! steps, and notes such as a run's end. The session writes one record per commit through
//! [`koharu_storage`]'s journal and replays them on open, so undo and redo survive a restart.
//!
//! Fork (chapter history, phase 1): upstream keeps undo in memory only and has no causes.

use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use revision::revisioned;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{BlobId, Change, ProducerId, Revision, RunId, patch::Operation};

/// Who started a change.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Actor {
    /// The user, in the window.
    User,
    /// An agent over MCP, named by its client.
    Agent { client: String },
}

/// Who made a commit and why.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Cause {
    pub actor: Actor,
    /// What was done, such as "Edit translation", "Run" or an MCP tool's name.
    pub action: String,
    /// The agent's reason.
    pub reason: Option<String>,
    /// The action's arguments, as compact JSON.
    pub detail: Option<String>,
    /// Groups the commits of one run or tool call.
    pub run: Option<RunId>,
}

impl Cause {
    #[must_use]
    pub fn user(action: impl Into<String>) -> Self {
        Self::new(Actor::User, action)
    }

    #[must_use]
    pub fn new(actor: Actor, action: impl Into<String>) -> Self {
        Self {
            actor,
            action: action.into(),
            reason: None,
            detail: None,
            run: None,
        }
    }

    #[must_use]
    pub fn with_reason(mut self, reason: Option<String>) -> Self {
        self.reason = reason;
        self
    }

    #[must_use]
    pub fn with_detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail;
        self
    }

    #[must_use]
    pub fn in_run(mut self, run: RunId) -> Self {
        self.run = Some(run);
        self
    }
}

/// How a commit joins the undo steps.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Step {
    /// Its own undo step.
    Own,
    /// Its own undo step, together with these earlier `Off` commits (a release before its write).
    With(Vec<Revision>),
    /// Joins the undo step that holds this revision, or becomes its own when that step is gone.
    Join(Revision),
    /// Not an undo step until a later commit takes it in with [`Step::With`].
    Off,
}

/// What kind of commit a record is.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Kind {
    Edit(Step),
    /// Took back an undo step.
    Undo(Vec<Revision>),
    /// Took back undo commits.
    Redo(Vec<Revision>),
    /// Took back commits that never became an undo step, such as a failed write's release.
    Rollback(Vec<Revision>),
    /// Brought the project back to its state at this revision, as one undo step.
    Restore(Revision),
    /// Took back earlier commits, such as one tool call's release and write, as one undo step.
    Revert(Vec<Revision>),
}

#[revisioned(revision = 1)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Finished,
    /// Cut short; its finished pages are kept.
    Stopped,
    Failed,
}

/// A history record that isn't a commit.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Note {
    RunEnded {
        run: RunId,
        outcome: Outcome,
        error: Option<String>,
    },
}

/// One entry of a project's history.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub revision: Revision,
    /// Milliseconds since the Unix epoch.
    pub time: u64,
    pub event: Event,
}

#[derive(Clone, Debug)]
pub enum Event {
    Commit {
        cause: Arc<Cause>,
        kind: Kind,
        /// The producer the edit wrote as; `None` for the user's own hand.
        producer: Option<ProducerId>,
        label: Option<Arc<str>>,
        change: Change,
    },
    Note(Note),
}

#[revisioned(revision = 1)]
#[derive(Clone, Debug)]
pub(crate) enum StoredRecord {
    Commit {
        time: u64,
        cause: Cause,
        kind: Kind,
        producer: Option<ProducerId>,
        label: Option<String>,
        operations: Vec<Operation>,
    },
    Note {
        time: u64,
        note: Note,
    },
}

/// The undo and redo steps, each the revisions one undo takes back. The session applies every
/// commit's kind here as it commits and again as it replays the history on open, so both
/// paths build the same stacks.
#[derive(Debug, Default)]
pub(crate) struct Steps {
    pub(crate) undo: Vec<Vec<Revision>>,
    pub(crate) redo: Vec<Vec<Revision>>,
}

impl Steps {
    /// `known` says whether a revision is still undoable; a step names only those.
    pub(crate) fn track(
        &mut self,
        revision: Revision,
        kind: &Kind,
        known: impl Fn(Revision) -> bool,
    ) {
        match kind {
            Kind::Edit(Step::Own) | Kind::Restore(_) | Kind::Revert(_) => {
                self.push(vec![revision]);
            }
            Kind::Edit(Step::With(earlier)) => {
                let mut step = earlier
                    .iter()
                    .copied()
                    .filter(|earlier| known(*earlier))
                    .collect::<Vec<_>>();
                step.push(revision);
                self.push(step);
            }
            Kind::Edit(Step::Join(member)) => {
                match self
                    .undo
                    .iter_mut()
                    .rev()
                    .find(|step| step.contains(member))
                {
                    Some(step) => step.push(revision),
                    None => self.push(vec![revision]),
                }
            }
            Kind::Edit(Step::Off) | Kind::Rollback(_) => {}
            Kind::Undo(step) => {
                if self.undo.last() == Some(step) {
                    self.undo.pop();
                }
                self.redo.push(vec![revision]);
            }
            Kind::Redo(step) => {
                if self.redo.last() == Some(step) {
                    self.redo.pop();
                }
                self.undo.push(vec![revision]);
            }
        }
    }

    fn push(&mut self, step: Vec<Revision>) {
        self.undo.push(step);
        self.redo.clear();
    }
}

/// Every blob an operation references, before or after. Undoing or redoing it restores them, so
/// the journal keeps them while the record lasts.
pub(crate) fn blob_refs(operations: &[Operation]) -> BTreeSet<BlobId> {
    let mut blobs = BTreeSet::new();
    for operation in operations {
        operation.for_each_blob(&mut |blob| {
            blobs.insert(blob);
        });
    }
    blobs
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
