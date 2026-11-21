//! The text tools on the open chapter (step 9): find and replace and the script's export and
//! import. Each finds its edits and shows them first;
//! the edits the screen keeps are then applied through `cfmt`'s one batch edit, as one undo step.
//! A pick from the SFX glossary and a line typed in Review's list write through it too.

use anyhow::Context as _;
use cfmt::{
    lines::{self, Find, LineChange, LineEdit},
    script,
};
use koharu_desktop::Desktop;
use koharu_scene::{Cause, Snapshot, Step};
use serde::Deserialize;
use specta::Type;
use tauri::{State, WebviewWindow};
use tauri_runtime_cef::CefRuntime;

use super::{ChannelExt as _, Error, canvas::CanvasChannel, chapter, project::CurrentProject};

/// What the edits came from, which names their undo step in the chapter's history.
#[derive(Clone, Copy, Debug, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LineEditSource {
    FindAndReplace,
    Script,
    /// An SFX picked from the shared glossary on an sfx block, written as the user.
    Sfx,
    /// A line's Japanese or English typed in Review's list.
    Review,
}

impl LineEditSource {
    fn action(self) -> &'static str {
        match self {
            Self::FindAndReplace => "Find and replace",
            Self::Script => "Import script",
            Self::Sfx => "Pick SFX",
            Self::Review => "Edit in Review",
        }
    }
}

/// The open chapter's snapshot, and what to call it: its series and chapter, or the project's name.
async fn open(project: &CurrentProject) -> anyhow::Result<(Snapshot, String)> {
    let project = project.project.lock().await;
    let project = project.as_ref().context("no project is open")?;
    let title = match chapter::chapter_of(project.session.project_id()) {
        Some((series, chapter)) => format!("{series} {chapter}"),
        None => project.name.clone(),
    };
    Ok((project.snapshot(), title))
}

/// Every line `find` would change, with its text now, in reading order. Nothing changes yet.
#[tauri::command]
#[specta::specta]
pub(crate) async fn find_lines(
    find: Find,
    project: State<'_, CurrentProject>,
) -> Result<Vec<LineChange>, Error> {
    let (snapshot, _) = open(&project).await?;
    let edits = lines::find(&snapshot, &find)?;
    Ok(lines::changes(&snapshot, &edits)?)
}

/// Applies `edits` as the user's, as one undo step, with the line checks in the same step. Nothing
/// happens when none changes anything.
#[tauri::command]
#[specta::specta]
pub(crate) async fn apply_line_edits(
    edits: Vec<LineEdit>,
    source: LineEditSource,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> Result<(), Error> {
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let cause = Cause::user(source.action());
        let Some((patch, layers)) = lines::patch(&project.snapshot(), &edits)? else {
            return Ok(());
        };
        let commit = project.session.commit(patch, &cause, Step::Own).await?;
        let commit = chapter::after_edit(project, commit, &layers, &cause).await;
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

/// Picks where the script goes and writes it. Its path, or None when the dialog is cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn export_script(
    window: WebviewWindow<CefRuntime>,
    project: State<'_, CurrentProject>,
) -> Result<Option<String>, Error> {
    let (snapshot, title) = open(&project).await?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Script", &["txt"])
        .set_file_name(format!("{title} script.txt"))
        .set_parent(&window)
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let text = script::write(&snapshot, &title)?;
    let path = file.path().to_owned();
    std::fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

/// Picks a script and reads it against the open chapter: the lines it would change, with their
/// text now, in reading order. Nothing changes yet. None when the dialog is cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn read_script(
    window: WebviewWindow<CefRuntime>,
    project: State<'_, CurrentProject>,
) -> Result<Option<Vec<LineChange>>, Error> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Script", &["txt"])
        .set_parent(&window)
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let (snapshot, _) = open(&project).await?;
    let edits = script::read(&snapshot, &text)?;
    Ok(Some(lines::changes(&snapshot, &edits)?))
}
