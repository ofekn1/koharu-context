//! The Chapter tab's History panel (chapter history, phase 3): the open chapter's history as
//! [`cfmt::history`] reads it, and taking an entry back. Restoring is the user's alone: the MCP
//! server only reads the history.

use anyhow::Context as _;
use cfmt::history::{self, Changes, Entry, History};
use koharu_desktop::Desktop;
use koharu_scene::{Cause, Commit, Revision};
use serde::Serialize;
use specta::Type;
use tauri::State;

use super::{ChannelExt as _, Error, canvas::CanvasChannel, project::CurrentProject};

/// The open chapter's newest `limit` history entries, each with its first block changes.
#[tauri::command]
#[specta::specta]
pub(crate) async fn chapter_history(
    limit: u32,
    project: State<'_, CurrentProject>,
) -> Result<History, Error> {
    let project = project.project.lock().await;
    let project = project.as_ref().context("no project is open")?;
    Ok(history::history(
        &project.session,
        None,
        usize::try_from(limit)?.max(1),
        None,
    )?)
}

/// The entry that ends at `revision`, with every block change it made.
#[tauri::command]
#[specta::specta]
pub(crate) async fn history_entry(
    revision: Revision,
    project: State<'_, CurrentProject>,
) -> Result<Entry, Error> {
    let project = project.project.lock().await;
    let project = project.as_ref().context("no project is open")?;
    Ok(history::entry(&project.session, revision)?)
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reverted {
    Done,
    /// A later commit changed again what the entry changed, so it can't be taken back alone.
    Conflict {
        /// What changed since, as it is now. Empty when it was something other than a block's
        /// fields or a page's counts.
        since: Changes,
        reason: String,
    },
}

/// Takes back the entry that ends at `revision`, all its commits as one undo step.
#[tauri::command]
#[specta::specta]
pub(crate) async fn revert(
    revision: Revision,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<Reverted, Error> {
    let commit = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let revisions = history::commits(&project.session, revision)?;
        match project
            .session
            .revert(revisions, &Cause::user("Undo just this"))
            .await
        {
            Ok(commit) => {
                project.reconcile_page();
                (commit, project.active_page())
            }
            Err(koharu_scene::Error::PatchConflict(reason)) => {
                return Ok(Reverted::Conflict {
                    since: history::changed_since(&project.session, revision)?,
                    reason,
                });
            }
            Err(error) => return Err(error.into()),
        }
    };
    show(&desktop, &canvas_channel, commit).await?;
    Ok(Reverted::Done)
}

/// Brings the chapter back to `revision`, as one undo step.
#[tauri::command]
#[specta::specta]
pub(crate) async fn restore_to(
    revision: Revision,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<(), Error> {
    let commit = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let commit = project
            .session
            .restore_to(revision, &Cause::user("Restore"))
            .await?;
        project.reconcile_page();
        (commit, project.active_page())
    };
    show(&desktop, &canvas_channel, commit).await?;
    Ok(())
}

/// Shows the commit on the canvas, as undo does.
async fn show(
    desktop: &Desktop,
    canvas_channel: &CanvasChannel,
    (commit, page): (Commit, Option<koharu_scene::EntityId>),
) -> anyhow::Result<()> {
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}
