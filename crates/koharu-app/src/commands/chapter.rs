//! Stage 2 and Send in the editor (the fork's own): the open chapter's
//! tags, for the tag fields in Properties, the layer list and the Chapter tab, and Send, its runs and
//! writing a run's English back. The tags, Send and the write are `cfmt`'s; this is the glue to the
//! open project.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use cfmt::{
    after_write, agent,
    flags::{self, Check, LineFlag},
    font::{self, ApplyPreview, TagFonts},
    labels,
    llm::{
        self, Budget, Estimate, Hosted, KeyInfo, LocalKind, LocalModel, LocalServer, ModelInfo, OpenRouter,
    },
    names::{self, Unlisted},
    overflow::{self, Misfit},
    runs::{ChapterTranslation, Runs, split_ref},
    send::{self, Chapter, ChapterBlock, NeedsOcr, SendChoice, SendModel, ShownModels, Source},
    series::{Character, Series},
    stale,
    tags::{self, PageBlocks, TagEdit},
    writeback::{self, WriteLine, WritePlan},
};
use image::RgbaImage;
use koharu_desktop::Desktop;
use koharu_pipeline::{Pipeline, PipelineConfig, Stage};
use koharu_renderer::{DefaultFont, DefaultFontChoice, RenderDiagnostic, Renderer};
use koharu_scene::{Cause, Commit, EntityId, ProjectId, Revision, Snapshot, Step};
use koharu_secrets::ExposeSecret as _;
use koharu_translator::{ModelSelection, Provider, ProvidersConfig, Translator};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{State, ipc::IpcResponse};

use super::{
    ChannelExt as _, Error,
    canvas::CanvasChannel,
    project::{CurrentProject, Project},
    second_reading::{self, SecondReading},
    series,
};

/// The series chapters opened since the app started, by project. A project opened from upstream's
/// project list isn't one, so it has no characters to tag with.
static CHAPTERS: Mutex<BTreeMap<ProjectId, (String, String)>> = Mutex::new(BTreeMap::new());

/// Called by the series home before it opens a chapter's project.
pub(crate) fn opened(project: ProjectId, series: &str, chapter: &str) {
    CHAPTERS
        .lock()
        .insert(project, (series.to_owned(), chapter.to_owned()));
}

/// The series and chapter a project was opened as, if the series home opened it.
pub(crate) fn chapter_of(project: ProjectId) -> Option<(String, String)> {
    CHAPTERS.lock().get(&project).cloned()
}

/// The desktop's renderer, which the overflow check lays pages out with. Set once at startup,
/// since upstream's edits that run the line checks own no desktop to pass it down from.
static RENDERER: OnceLock<Renderer> = OnceLock::new();

/// Called at startup with the desktop's renderer. A block with no font of its own letters in its
/// tag's font from the chapter's copy of its series' fonts.
pub(crate) fn use_renderer(renderer: Renderer) {
    renderer.use_default_font(DefaultFont {
        reads: vec![
            <tags::Tags as koharu_scene::Component>::KIND.to_owned(),
            <koharu_scene::TextRole as koharu_scene::Component>::KIND.to_owned(),
        ],
        pick: Box::new(|snapshot, content| {
            Ok(
                font::block_font(snapshot, content)?.map(|font| DefaultFontChoice {
                    family: font.font,
                    weight: font.weight,
                    style: font.style,
                }),
            )
        }),
    });
    let _ = RENDERER.set(renderer);
}

/// Runs the computed checks and commits the flags that changed with `cause`, as `step`: on the
/// `edited` layers, or every layer with None, stale lines and the overflow check on
/// their pages; and the checks after Write on the whole chapter, since one line's edit can
/// change another's (its ellipses). None when none changed, or when the project isn't a chapter of
/// a series and so has no runs or glossary.
pub(crate) async fn check_lines(
    project: &mut Project,
    edited: Option<&[EntityId]>,
    cause: &Cause,
    step: Step,
) -> Result<Option<Commit>> {
    let Some((series_id, chapter)) = chapter_of(project.session.project_id()) else {
        return Ok(None);
    };
    let library = series::library()?;
    let loaded = library.load(&series_id)?;
    let runs = Runs::new(&library.dir(&series_id)?);
    let snapshot = project.snapshot();
    let blocks = send::blocks(&snapshot)?;
    let edited = blocks
        .iter()
        .filter(|block| edited.is_none_or(|layers| layers.contains(&block.layer)))
        .cloned()
        .collect::<Vec<_>>();
    let found = stale::check(&edited, &runs, &series_id, &chapter);
    let mut checked = vec![stale::checked(&edited, &found)];
    checked.extend(after_write::check(&blocks, &loaded));
    let pages = if overflow::written(&blocks) {
        edited.iter().map(|block| block.page).collect()
    } else {
        BTreeSet::new()
    };
    let (laid_out, misfits) = lay_out(&snapshot, &pages).await;
    checked.push(overflow::check(&blocks, &laid_out, &misfits));
    let patch = flags::replace(&snapshot, &checked)?;
    if patch.is_empty() {
        return Ok(None);
    }
    Ok(Some(project.session.commit(patch, cause, step).await?))
}

/// Lays out `pages` (counted from 1) and returns those it laid out, with what the renderer reported
/// on them that the overflow check reads. A page that fails is left out, so its lines keep their
/// flags, and logged.
async fn lay_out(
    snapshot: &Snapshot,
    pages: &BTreeSet<u32>,
) -> (BTreeSet<u32>, BTreeMap<EntityId, Vec<Misfit>>) {
    let mut laid_out = BTreeSet::new();
    let mut misfits = BTreeMap::<EntityId, Vec<Misfit>>::new();
    let Some(renderer) = RENDERER.get().filter(|_| !pages.is_empty()) else {
        return (laid_out, misfits);
    };
    let started = std::time::Instant::now();
    for (place, page) in (1..).zip(snapshot.pages()) {
        if !pages.contains(&place) {
            continue;
        }
        let diagnostics = match renderer.text_diagnostics(snapshot, page.id()).await {
            Ok(diagnostics) => diagnostics,
            Err(error) => {
                tracing::warn!(page = place, error = %format!("{error:#}"), "the overflow check couldn't lay out a page");
                continue;
            }
        };
        laid_out.insert(place);
        for diagnostic in diagnostics {
            let (entity, misfit) = match diagnostic {
                RenderDiagnostic::TextOverflow {
                    entity,
                    available,
                    actual_width,
                    actual_height,
                    font_size,
                } => (
                    entity,
                    Misfit::Overflow {
                        width: actual_width,
                        height: actual_height,
                        box_width: available.width,
                        box_height: available.height,
                        font_size,
                    },
                ),
                RenderDiagnostic::TextBelowReadableSize {
                    entity,
                    font_size,
                    minimum_font_size,
                } => (
                    entity,
                    Misfit::TooSmall {
                        font_size,
                        minimum: minimum_font_size,
                    },
                ),
                RenderDiagnostic::MissingAsset { .. } => continue,
            };
            misfits.entry(entity).or_default().push(misfit);
        }
    }
    tracing::debug!(
        pages = laid_out.len(),
        flagged = misfits.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "the overflow check laid out pages"
    );
    (laid_out, misfits)
}

/// The fork's hook after a hand edit of lines, the window's or an agent's: the chapter is checked
/// in the edit's own undo step, so undo takes the flags back with it, with stale lines and the
/// overflow check on the `edited` layers, those whose Japanese, English or lettering it changed.
/// Returns the newest commit. A failed check never fails the edit: it's logged, and the next open
/// or Write checks again.
pub(crate) async fn after_edit(
    project: &mut Project,
    edit: Commit,
    edited: &[EntityId],
    cause: &Cause,
) -> Commit {
    match check_lines(project, Some(edited), cause, Step::Join(edit.revision)).await {
        Ok(Some(commit)) => commit,
        Ok(None) => edit,
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "the line checks failed");
            edit
        }
    }
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ChapterTags {
    /// The series the open project is a chapter of. None for a project outside a series.
    pub series: Option<ChapterSeries>,
    /// Why the series' `series.json` didn't load.
    pub series_error: Option<String>,
    pub pages: Vec<PageBlocks>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ChapterSeries {
    pub id: String,
    pub title: String,
    pub chapter: String,
    /// Who the speaker, spoken to and talked about are picked from.
    pub characters: Vec<Character>,
}

/// The open project's text blocks with their tags, in reading order. None when no project is open.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_chapter_tags(
    project: State<'_, CurrentProject>,
) -> std::result::Result<Option<ChapterTags>, Error> {
    let (snapshot, id) = {
        let project = project.project.lock().await;
        let Some(project) = project.as_ref() else {
            return Ok(None);
        };
        (project.snapshot(), project.session.project_id())
    };
    let pages = tags::chapter(&snapshot)?;
    let listed = CHAPTERS.lock().get(&id).cloned();
    let (series, series_error) = match listed {
        None => (None, None),
        Some((series_id, chapter)) => {
            match series::library().and_then(|library| library.load(&series_id)) {
                Ok(loaded) => (
                    Some(ChapterSeries {
                        id: series_id,
                        title: loaded.display_title().to_owned(),
                        chapter,
                        characters: loaded.characters,
                    }),
                    None,
                ),
                Err(error) => (None, Some(format!("{error:#}"))),
            }
        }
    };
    Ok(Some(ChapterTags {
        series,
        series_error,
        pages,
    }))
}

/// Applies `edits`, in order, to each layer's tags, as one undo step. Translate and `not_text`
/// decide which lines the checks after Write judge, so the chapter is checked in the same step.
#[tauri::command]
#[specta::specta]
pub(crate) async fn set_block_tags(
    layers: Vec<EntityId>,
    edits: Vec<TagEdit>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<(), Error> {
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let Some(patch) = tags::edit(&project.snapshot(), &layers, &edits)? else {
            return Ok(());
        };
        let cause = Cause::user("Edit tags");
        let commit = project.session.commit(patch, &cause, Step::Own).await?;
        // Tags don't change what a run was sent with, so no line is checked for stale Japanese.
        let commit = after_edit(project, commit, &[], &cause).await;
        (commit, project.active_page())
    };
    // As upstream's edits do, so the canvas keeps up with the project's revision.
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

/// Marks every line of the open chapter reviewed but the flagged ones, as one undo step, with
/// how many it marked and left in the history. Nothing happens when no line is left to mark.
#[tauri::command]
#[specta::specta]
pub(crate) async fn review_chapter(
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<(), Error> {
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let Some((patch, review)) = tags::review_chapter(&project.snapshot())? else {
            return Ok(());
        };
        let lines = |count: usize| match count {
            1 => "1 line".to_owned(),
            count => format!("{count} lines"),
        };
        let mut reason = format!("{} marked reviewed", lines(review.marked));
        if review.flagged > 0 {
            reason += &format!("; {} flagged left to review", lines(review.flagged));
        }
        let cause = Cause::user("Mark chapter reviewed").with_reason(Some(reason));
        let commit = project.session.commit(patch, &cause, Step::Own).await?;
        // As `set_block_tags`: tags change nothing a run was sent with.
        let commit = after_edit(project, commit, &[], &cause).await;
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

/// Leaves the user's note from Read mode on a block, in place of the one it has, as one undo step.
/// Nothing happens when the block has that note already.
#[tauri::command]
#[specta::specta]
pub(crate) async fn leave_block_note(
    layer: EntityId,
    note: String,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<(), Error> {
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let Some(patch) = flags::leave_note(&project.snapshot(), layer, &note)? else {
            return Ok(());
        };
        let commit = project
            .session
            .commit(patch, &Cause::user("Note from Read mode"), Step::Own)
            .await?;
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

/// Clears one flag from a block, as the user's, as one undo step. Nothing happens when the block has
/// that flag no longer.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clear_block_flag(
    layer: EntityId,
    flag: LineFlag,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<(), Error> {
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let Some(patch) = flags::clear(&project.snapshot(), layer, &flag)? else {
            return Ok(());
        };
        let commit = project
            .session
            .commit(patch, &Cause::user("Clear flag"), Step::Own)
            .await?;
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

/// Answers a block's flag of `check` *Not a problem*, as the user's, as one undo step: the
/// check raises it again once the line's Japanese or English changes. Nothing happens when the
/// block has that flag no longer.
#[tauri::command]
#[specta::specta]
pub(crate) async fn answer_block_flag(
    layer: EntityId,
    check: Check,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<(), Error> {
    let (commit, page) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let Some(patch) = flags::answer(&project.snapshot(), layer, check)? else {
            return Ok(());
        };
        let commit = project
            .session
            .commit(patch, &Cause::user("Not a problem"), Step::Own)
            .await?;
        (commit, project.active_page())
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(())
}

/// The open chapter's fonts, for the Inspector with no block selected, and its series' when it's a
/// series chapter. None with no project open.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_chapter_fonts(
    project: State<'_, CurrentProject>,
) -> std::result::Result<Option<ChapterFonts>, Error> {
    let project = project.project.lock().await;
    let Some(project) = project.as_ref() else {
        return Ok(None);
    };
    let series = match chapter_of(project.session.project_id()) {
        Some((id, chapter)) => {
            let series = series::library()?.load(&id)?;
            Some(SeriesFonts {
                title: series.display_title().to_owned(),
                fonts: series.fonts,
                series: id,
                chapter,
            })
        }
        None => None,
    };
    Ok(Some(ChapterFonts {
        chapter: font::chapter(&project.snapshot())?,
        series,
    }))
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ChapterFonts {
    pub chapter: font::ChapterFontsView,
    /// Its series' fonts now, None outside a series.
    pub series: Option<SeriesFonts>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct SeriesFonts {
    pub series: String,
    pub title: String,
    /// The chapter's ID in the series.
    pub chapter: String,
    pub fonts: TagFonts,
}

/// The open series chapter's series' fonts now.
fn open_series_fonts(project: &Project) -> Result<TagFonts> {
    let (series, _) =
        chapter_of(project.session.project_id()).context("the project isn't a series chapter")?;
    Ok(series::library()?.load(&series)?.fonts)
}

/// What applying the series' fonts to the open chapter changes, for the dialog that asks first.
#[tauri::command]
#[specta::specta]
pub(crate) async fn preview_series_fonts(
    project: State<'_, CurrentProject>,
) -> std::result::Result<ApplyPreview, Error> {
    let project = project.project.lock().await;
    let project = project.as_ref().context("no project is open")?;
    let fonts = open_series_fonts(project)?;
    Ok(font::preview(&project.snapshot(), &fonts)?)
}

/// Letters the open chapter in its series' fonts as one undo step: the chapter takes a copy of
/// them, and its blocks not set by hand, with `hand_set_too` every block, go on their tag's font.
#[tauri::command]
#[specta::specta]
pub(crate) async fn apply_series_fonts(
    hand_set_too: bool,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<(), Error> {
    let cause = Cause::user("Apply the series' fonts");
    letter_in_series_fonts(&desktop, &project, &canvas_channel, hand_set_too, &cause).await?;
    Ok(())
}

/// What applying the series' fonts did.
pub(super) struct FontsApplied {
    /// The blocks that letter in another font now.
    pub changes: u32,
    /// The blocks set by hand, left on their own font.
    pub kept: usize,
}

pub(super) async fn letter_in_series_fonts(
    desktop: &Desktop,
    project: &CurrentProject,
    canvas_channel: &CanvasChannel,
    hand_set_too: bool,
    cause: &Cause,
) -> Result<FontsApplied> {
    let (commit, page, applied) = {
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let fonts = open_series_fonts(project)?;
        let snapshot = project.snapshot();
        let preview = font::preview(&snapshot, &fonts)?;
        let mut applied = FontsApplied {
            changes: preview.changes,
            kept: preview.hand_set.len(),
        };
        if hand_set_too {
            applied.changes += u32::try_from(
                preview
                    .hand_set
                    .iter()
                    .filter(|block| block.own.as_ref() != fonts.font_for(block.block_type))
                    .count(),
            )?;
            applied.kept = 0;
        }
        let Some(patch) = font::apply(&snapshot, &fonts, hand_set_too)? else {
            return Ok(applied);
        };
        let commit = project.session.commit(patch, cause, Step::Own).await?;
        // Every block may letter differently, so the overflow check lays out every page again.
        let layers = send::blocks(&commit.snapshot)?
            .iter()
            .map(|block| block.layer)
            .collect::<Vec<_>>();
        let commit = after_edit(project, commit, &layers, cause).await;
        (commit, project.active_page(), applied)
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(applied)
}

/// A block's box cut from its page's original art at full size, with [`agent::BLOCK_MARGIN`]
/// around it: what Review shows under the selected line, and what the MCP
/// server's `view_block` gives the agent.
pub(crate) struct BlockCrop {
    pub page: EntityId,
    /// The box it's cut around (left, top, right, bottom, in page pixels), as `agent::block_box`
    /// takes it.
    pub area: [f64; 4],
    pub image: RgbaImage,
}

pub(crate) async fn block_crop(snapshot: &Snapshot, layer: EntityId) -> Result<BlockCrop> {
    let page = snapshot
        .pages()
        .find(|page| {
            page.text_group()
                .ok()
                .flatten()
                .and_then(|group| group.text_layers().ok())
                .is_some_and(|mut layers| layers.any(|text| text.id() == layer))
        })
        .with_context(|| format!("no text block {layer} in the open chapter"))?
        .id();
    let width = snapshot.page(page)?.page()?.width;
    let area =
        agent::block_box(snapshot, layer)?.with_context(|| format!("block {layer} has no box"))?;
    let art = second_reading::source(snapshot, page).await?;
    let image = tokio_rayon::spawn(move || agent::crop_block(&art.to_rgba8(), width, area)).await?;
    Ok(BlockCrop { page, area, image })
}

#[derive(Type)]
#[specta(transparent)]
pub(crate) struct CropBytes(#[specta(type = Vec<u8>)] Vec<u8>);

impl IpcResponse for CropBytes {
    fn body(self) -> tauri::Result<tauri::ipc::InvokeResponseBody> {
        Ok(self.0.into())
    }
}

/// The selected line's box from the original art, as WebP, for Review.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_block_crop(
    layer: EntityId,
    project: State<'_, CurrentProject>,
) -> std::result::Result<CropBytes, Error> {
    let snapshot = project
        .project
        .lock()
        .await
        .as_ref()
        .context("no project is open")?
        .snapshot();
    let crop = block_crop(&snapshot, layer).await?.image;
    let bytes = tokio_rayon::spawn(move || {
        webp::Encoder::from_rgba(crop.as_raw(), crop.width(), crop.height())
            .encode(90.0)
            .to_vec()
    })
    .await;
    Ok(CropBytes(bytes))
}

// --- Send ---------------------------------------------------------------------------------

/// The open chapter, for Send: its series and folder, its runs, the project as it is now and its
/// blocks.
pub(crate) struct OpenChapter {
    pub(crate) series: Series,
    pub(crate) chapter: String,
    /// The series' own folder.
    pub(crate) dir: PathBuf,
    pub(crate) runs: Runs,
    pub(crate) snapshot: koharu_scene::Snapshot,
    pub(crate) blocks: Vec<ChapterBlock>,
}

/// The open project's snapshot, and the series and chapter it is.
async fn open_project(
    project: &CurrentProject,
) -> Result<(koharu_scene::Snapshot, String, String)> {
    let (snapshot, id) = {
        let project = project.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        (project.snapshot(), project.session.project_id())
    };
    let (series, chapter) = chapter_of(id).context(
        "this project isn't a chapter of a series: open it from the series home to Send it",
    )?;
    Ok((snapshot, series, chapter))
}

pub(crate) async fn open_chapter(project: &CurrentProject) -> Result<OpenChapter> {
    let (snapshot, series_id, chapter) = open_project(project).await?;
    let library = series::library()?;
    let series = library.load(&series_id)?;
    let dir = library.dir(&series_id)?;
    Ok(OpenChapter {
        runs: Runs::new(&dir),
        blocks: send::blocks(&snapshot)?,
        snapshot,
        dir,
        series,
        chapter,
    })
}

/// A chapter being read: the open one, as the window holds it, or another of a series, read from
/// its saved project without opening it, so the window keeps showing what it shows.
pub(crate) struct ChapterRead {
    pub(crate) series: Series,
    pub(crate) chapter: String,
    pub(crate) snapshot: koharu_scene::Snapshot,
    /// A closed chapter's project, held open (its lock taken) while it's read.
    _saved: Option<koharu_scene::Session>,
}

/// How long to wait for a project that something else has open. A read holds one for a moment.
const PROJECT_WAIT: Duration = Duration::from_secs(10);

/// Opens a project, waiting while something else has it open. Opening takes the project's one
/// lock, for a read too, and an agent can be reading a chapter as the user opens it.
pub(crate) async fn open_saved(path: &Path) -> Result<koharu_scene::Session> {
    let start = Instant::now();
    loop {
        match koharu_scene::Session::open(path).await {
            Err(error) if error.is_locked() && start.elapsed() < PROJECT_WAIT => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            opened => {
                return opened.with_context(|| format!("failed to open {}", path.display()));
            }
        }
    }
}

/// The chapter `chapter` of `series`, whose project is at `path`: from the window when it's open
/// there, or from its saved project, which stays open (its lock taken) while the session is kept.
/// The window is asked again while the project is taken, since the window may be opening it.
pub(crate) async fn saved_or_open(
    project: &CurrentProject,
    series: &str,
    chapter: &str,
    path: &Path,
) -> Result<(koharu_scene::Snapshot, Option<koharu_scene::Session>)> {
    let start = Instant::now();
    loop {
        if let Some((snapshot, Some((open_series, open_chapter)))) = open_snapshot(project).await
            && open_series == series
            && open_chapter == chapter
        {
            return Ok((snapshot, None));
        }
        match koharu_scene::Session::open(path).await {
            Ok(saved) => return Ok((saved.snapshot(), Some(saved))),
            Err(error) if error.is_locked() && start.elapsed() < PROJECT_WAIT => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("failed to open {}", path.display()));
            }
        }
    }
}

/// The open project's snapshot as the window holds it, with the series and chapter it is when
/// it's a chapter of a series; `None` with no project open.
pub(crate) async fn open_snapshot(
    project: &CurrentProject,
) -> Option<(koharu_scene::Snapshot, Option<(String, String)>)> {
    let project = project.project.lock().await;
    project
        .as_ref()
        .map(|project| (project.snapshot(), chapter_of(project.session.project_id())))
}

/// The chapter `chapter` of `series` to read, either left out for the open chapter's. A chapter
/// with no series is the open chapter's series'.
pub(crate) async fn chapter_read(
    project: &CurrentProject,
    series: Option<String>,
    chapter: Option<String>,
) -> Result<ChapterRead> {
    let open_chapter = open_snapshot(project).await.and_then(|(_, of)| of);
    let series_id = series
        .or_else(|| open_chapter.as_ref().map(|(series, _)| series.clone()))
        .context("no chapter of a series is open: give a series")?;
    let library = series::library()?;
    let loaded = library.load(&series_id)?;
    let chapter_id = match chapter {
        Some(chapter) => chapter,
        None => match &open_chapter {
            Some((open_series, open_chapter)) if *open_series == series_id => open_chapter.clone(),
            _ => bail!("give a chapter of {series_id}: it isn't the open chapter's series"),
        },
    };
    let entry = loaded
        .chapters
        .iter()
        .find(|entry| entry.id == chapter_id)
        .with_context(|| format!("{series_id} has no chapter {chapter_id}"))?;
    let path = library.project_path(&loaded, entry)?;
    ensure!(path.is_dir(), "chapter {chapter_id} has no pages yet");
    let (snapshot, saved) = saved_or_open(project, &series_id, &chapter_id, &path).await?;
    Ok(ChapterRead {
        series: loaded,
        chapter: chapter_id,
        snapshot,
        _saved: saved,
    })
}

/// A character or term of the series, as the Send panel lists it to pick what goes out.
#[derive(Clone, Debug, Serialize, Type)]
pub struct GlossaryEntry {
    pub id: String,
    pub term: bool,
    /// Its first Japanese name or form.
    pub japanese: String,
    pub english: Option<String>,
    /// Lines of this chapter it comes up in.
    #[specta(type = f64)]
    pub lines: u32,
    pub always_send: bool,
    /// Goes out unless the panel changes it: it comes up, or it's pinned.
    pub needed: bool,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct RunSummary {
    /// `<variant>/<run id>`.
    pub run: String,
    pub variant: String,
    pub created_at: String,
    pub cost_usd: Option<f64>,
    #[specta(type = f64)]
    pub calls: usize,
    /// Characters and terms it sent, for a run that lists them.
    #[specta(type = Option<f64>)]
    pub glossary: Option<usize>,
    /// Blocks it has English for, of the blocks it covered.
    #[specta(type = f64)]
    pub translated: usize,
    #[specta(type = f64)]
    pub blocks: usize,
    /// Lines whose translation in Koharu is this run's.
    #[specta(type = f64)]
    pub held: usize,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ChapterSend {
    pub series: String,
    pub chapter: String,
    #[specta(type = f64)]
    pub blocks: usize,
    /// Blocks Send translates: the rest are `not_text`, have Translate off or have no Japanese.
    #[specta(type = f64)]
    pub sent: usize,
    /// Text layers Send would translate but leaves out, having no Japanese and holding no text the
    /// user, an agent or a run wrote: their pages need OCR.
    pub no_japanese: Vec<NeedsOcr>,
    #[specta(type = f64)]
    pub reviewed: usize,
    /// Lines Send translates that carry a who's who tag: a speaker, who it's spoken to or who it
    /// talks about. With the switch off they aren't sent, and the panel says so.
    #[specta(type = f64)]
    pub whos_who: usize,
    /// The series' characters and terms, in its order.
    pub glossary: Vec<GlossaryEntry>,
    /// Send sends the series' summary, translation notes and style rules: the series' switch.
    pub series_text: bool,
    /// Words in the chapter's Japanese that look like names or terms but aren't in the glossary
    ///, on the most lines first.
    pub unlisted: Vec<Unlisted>,
    /// Lines whose translation the user typed.
    #[specta(type = f64)]
    pub typed: usize,
    /// Lines with no translation.
    #[specta(type = f64)]
    pub empty: usize,
    /// The chapter's whole-chapter runs, Send's on every model and stage 1's, newest first: an Ask
    /// again run is written from where it was asked.
    pub runs: Vec<RunSummary>,
    /// Runs whose file didn't load, each with why.
    pub unreadable_runs: Vec<String>,
    /// Send's own model, which the picker starts on.
    pub model: SendModel,
    pub default_cap_usd: f64,
    pub runs_folder: String,
}

fn summary(run: String, translation: &ChapterTranslation, blocks: &[ChapterBlock]) -> RunSummary {
    let held = blocks
        .iter()
        .filter(|block| {
            block.held.as_ref().and_then(|held| held.run.as_deref()) == Some(run.as_str())
        })
        .count();
    RunSummary {
        held,
        variant: translation.variant.clone(),
        created_at: translation.created_at.to_rfc3339(),
        cost_usd: translation.cost_usd(),
        glossary: translation.glossary.as_ref().map(Vec::len),
        calls: translation.calls.len(),
        translated: translation.translated(),
        blocks: translation.blocks.len(),
        run,
    }
}

/// The lines Send sends that carry a who's who tag: a speaker, who it's spoken to or who it
/// talks about.
fn whos_who_lines(blocks: &[ChapterBlock]) -> usize {
    blocks
        .iter()
        .filter(|block| {
            let tags = &block.tags;
            block.goes_out()
                && (tags
                    .speaker
                    .as_deref()
                    .is_some_and(|speaker| !speaker.is_empty())
                    || !tags.addressee.is_empty()
                    || !tags.refers_to.is_empty())
        })
        .count()
}

/// The text layers Send would translate but leaves out, having no Japanese, that need OCR.
fn no_japanese(blocks: &[ChapterBlock]) -> Vec<NeedsOcr> {
    blocks
        .iter()
        .filter(|block| block.sent() && block.needs_ocr())
        .map(|block| NeedsOcr {
            layer: block.layer,
            page: block.page,
        })
        .collect()
}

/// What the Chapter tab shows about Send. Free: it reads the project and the runs folder only.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_chapter_send(
    project: State<'_, CurrentProject>,
) -> std::result::Result<Option<ChapterSend>, Error> {
    let id = {
        let project = project.project.lock().await;
        let Some(project) = project.as_ref() else {
            return Ok(None);
        };
        project.session.project_id()
    };
    if !CHAPTERS.lock().contains_key(&id) {
        return Ok(None);
    }
    let open = open_chapter(&project).await?;
    let (series, chapter) = (&open.series.series, &open.chapter);
    let appearances = send::appearances(&open.series, &open.blocks);
    let needed = send::needed(&open.series, &open.blocks);
    let entry = |id: &String, term, japanese: &[String], english: &Option<String>, always_send| {
        GlossaryEntry {
            id: id.clone(),
            term,
            japanese: japanese.first().cloned().unwrap_or_default(),
            english: english.clone().filter(|english| !english.is_empty()),
            lines: appearances.get(id).copied().unwrap_or(0),
            always_send,
            needed: needed.contains(id),
        }
    };
    let characters = open
        .series
        .characters
        .iter()
        .map(|c| entry(&c.id, false, &c.names_ja, &c.english, c.always_send));
    let terms = open
        .series
        .terms
        .iter()
        .map(|t| entry(&t.id, true, &t.source_ja, &t.english, t.always_send));
    let glossary = characters.chain(terms).collect();
    let (runs, unreadable_runs) = open.runs.all_of_chapter(series, chapter)?;
    let runs = runs
        .into_iter()
        .filter(|(_, translation)| send::whole_chapter(&translation.variant))
        .map(|(run, translation)| summary(run, &translation, &open.blocks))
        .collect();
    let held = || open.blocks.iter().map(|block| block.held.as_ref());
    Ok(Some(ChapterSend {
        series: series.clone(),
        chapter: chapter.clone(),
        blocks: open.blocks.len(),
        sent: open.blocks.iter().filter(|block| block.goes_out()).count(),
        no_japanese: no_japanese(&open.blocks),
        reviewed: open
            .blocks
            .iter()
            .filter(|block| block.tags.reviewed)
            .count(),
        whos_who: whos_who_lines(&open.blocks),
        glossary,
        series_text: open.series.send_series_text,
        unlisted: names::unlisted(&open.series, &open.blocks),
        typed: held()
            .filter(|held| held.is_some_and(|held| held.typed))
            .count(),
        empty: held()
            .filter(|held| held.is_none_or(|held| held.text.trim().is_empty()))
            .count(),
        runs,
        unreadable_runs,
        model: SendModel::default(),
        default_cap_usd: llm::DEFAULT_MAX_COST_USD,
        runs_folder: series::library()?
            .dir(series)?
            .join(cfmt::runs::RUNS)
            .display()
            .to_string(),
    }))
}

/// What Send's panel warns about before a Send, for an agent: the MCP server's
/// `read_send_warnings`. The window counts its warnings from [`ChapterSend`]; this is the same
/// reads, with the lines each warning is about, by `read_chapter`'s page labels and block numbers.
pub(crate) async fn send_warnings(
    project: &CurrentProject,
    series: Option<String>,
    chapter: Option<String>,
) -> Result<serde_json::Value> {
    let open = chapter_read(project, series, chapter).await?;
    let blocks = send::blocks(&open.snapshot)?;
    let read = agent::read(&open.snapshot, &[])?;
    let place = |layer: EntityId| {
        read.iter().find_map(|page| {
            let line = page.lines.iter().find(|line| line.id == layer)?;
            Some(serde_json::json!({
                "page_label": page.label,
                "number": line.number,
                "id": layer,
                "japanese": line.japanese,
            }))
        })
    };
    let appearances = send::appearances(&open.series, &blocks);
    let no_english = |id: &String, japanese: &[String], english: &Option<String>| {
        let lines = appearances.get(id).copied().unwrap_or(0);
        (lines > 0
            && english
                .as_deref()
                .is_none_or(|english| english.trim().is_empty()))
        .then(|| serde_json::json!({ "id": id, "japanese": japanese.first(), "lines": lines }))
    };
    let names_without_english = open
        .series
        .characters
        .iter()
        .filter_map(|c| no_english(&c.id, &c.names_ja, &c.english))
        .chain(
            open.series
                .terms
                .iter()
                .filter_map(|t| no_english(&t.id, &t.source_ja, &t.english)),
        )
        .collect::<Vec<_>>();
    let names_not_in_glossary = names::unlisted_on(&open.series, &blocks)
        .into_iter()
        .map(|(word, on)| {
            serde_json::json!({
                "japanese": word.japanese,
                "honorific": word.honorific,
                "lines": on
                    .into_iter()
                    .filter_map(|index| place(blocks[index].layer))
                    .collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let lines = || read.iter().flat_map(|page| &page.lines);
    let mut flagged = BTreeMap::<&str, usize>::new();
    for flag in lines().flat_map(|line| &line.flagged) {
        *flagged.entry(flag.check.name()).or_default() += 1;
    }
    let whos_who = whos_who_lines(&blocks);
    Ok(serde_json::json!({
        "series": open.series.series,
        "chapter": open.chapter,
        "revision": open.snapshot.revision(),
        "lines": blocks.len(),
        "send_lines": blocks.iter().filter(|block| block.goes_out()).count(),
        // As find_suspect_lines calls them: its no_japanese is a line of letters or digits.
        "empty": no_japanese(&blocks)
            .into_iter()
            .filter_map(|line| place(line.layer))
            .collect::<Vec<_>>(),
        "names_without_english": names_without_english,
        "names_not_in_glossary": names_not_in_glossary,
        "unreviewed": lines().filter(|line| !line.reviewed).count(),
        "flagged": flagged,
        "whos_who_off": (!SendSettings::load()?.whos_who && whos_who > 0).then_some(whos_who),
    }))
}

/// Chooses the English for a character or term of the open chapter's series, from the Chapter
/// tab's list of names that come up with none.
#[tauri::command]
#[specta::specta]
pub(crate) async fn set_series_english(
    id: String,
    english: String,
    project: State<'_, CurrentProject>,
) -> std::result::Result<(), Error> {
    let (_, series_id, _) = open_project(&project).await?;
    let english = english.trim().to_owned();
    if english.is_empty() {
        return Err(anyhow!("type the English first").into());
    }
    series::library()?.update(&series_id, |series| {
        let entry = series
            .characters
            .iter_mut()
            .find(|character| character.id == id)
            .map(|character| &mut character.english)
            .or_else(|| {
                series
                    .terms
                    .iter_mut()
                    .find(|term| term.id == id)
                    .map(|term| &mut term.english)
            })
            .with_context(|| format!("{series_id} has no character or term {id:?}"))?;
        *entry = Some(english);
        Ok(())
    })?;
    Ok(())
}

pub(crate) fn openrouter_key() -> Result<Option<String>> {
    Ok(koharu_secrets::get("openrouter")?.map(|key| key.expose_secret().to_owned()))
}

/// `source`'s hosted API, on the key upstream's provider for it keeps.
pub(crate) fn hosted(source: Source, budget: Budget) -> Result<Hosted> {
    let key = match source.prefix() {
        Some(name) => koharu_secrets::get(name)?.map(|key| key.expose_secret().to_owned()),
        None => None,
    };
    Hosted::new(source, key, budget)
}

/// The models the Chapter tab's picker offers, as the user chose them: Send's own, Gemini 4
/// Hydrogen and the smaller ones that passed the harness's bar, and any other OpenRouter model turned on, when
/// Koharu has OpenRouter's key; then the models upstream's LM Studio and OpenAI-compatible
/// providers list on this PC, and those its hosted providers list on the user's keys, but the ones
/// turned off. Free: the servers are asked what they have, and nothing is sent.
#[tauri::command]
#[specta::specta]
pub(crate) async fn list_send_models() -> std::result::Result<Vec<SendChoice>, Error> {
    let shown = shown_models()?;
    let mut choices = Vec::new();
    if has_openrouter_key()? {
        choices.extend(SendModel::cloud_choices());
        if !shown.added.is_empty() {
            // Named by OpenRouter's list when it answers, else by their IDs.
            let names = OpenRouter::new(None, Budget::new(0.0))?
                .list()
                .await
                .unwrap_or_default()
                .into_iter()
                .collect::<BTreeMap<_, _>>();
            choices.extend(shown.added.iter().map(|id| {
                openrouter_choice(id.clone(), names.get(id).cloned().unwrap_or(id.clone()))
            }));
        }
    }
    choices.extend(found_models().await?.0);
    choices.retain(|choice| shown.shows(&choice.model));
    Ok(choices)
}

/// A model in the picker's switch list: a choice, and whether the picker shows it.
#[derive(Clone, Debug, Serialize, Type)]
pub struct ModelSwitch {
    pub choice: SendChoice,
    pub shown: bool,
}

/// *Choose models*' list: every model the picker could show, and the sources whose list didn't
/// load, so a failed list isn't taken for a missing key.
#[derive(Clone, Debug, Serialize, Type)]
pub struct ModelSwitches {
    pub switches: Vec<ModelSwitch>,
    pub failed: Vec<SourceFailure>,
}

/// A source whose model list didn't load, and why.
#[derive(Clone, Debug, Serialize, Type)]
pub struct SourceFailure {
    pub source: Source,
    pub error: String,
}

/// Every model the picker could show, each with whether it does: with OpenRouter's key, Send's
/// preselected models then every other model OpenRouter's public list has, by name; then the
/// models found on this PC and on the user's keys. Free, as the picker's list is.
#[tauri::command]
#[specta::specta]
pub(crate) async fn list_model_switches() -> std::result::Result<ModelSwitches, Error> {
    let shown = shown_models()?;
    let mut choices = Vec::new();
    let mut failed = Vec::new();
    if has_openrouter_key()? {
        choices.extend(SendModel::cloud_choices());
        match OpenRouter::new(None, Budget::new(0.0))?.list().await {
            Ok(listed) => {
                let mut rest = listed
                    .into_iter()
                    .filter(|(id, _)| !SendModel::preselected(id))
                    .map(|(id, name)| openrouter_choice(id, name))
                    .collect::<Vec<_>>();
                rest.sort_by_key(|choice| choice.name.to_lowercase());
                choices.extend(rest);
            }
            Err(error) => failed.push(SourceFailure {
                source: Source::OpenRouter,
                error: format!("{error:#}"),
            }),
        }
    }
    let (found, found_failed) = found_models().await?;
    choices.extend(found);
    failed.extend(found_failed);
    Ok(ModelSwitches {
        switches: choices
            .into_iter()
            .map(|choice| ModelSwitch {
                shown: shown.shows(&choice.model),
                choice,
            })
            .collect(),
        failed,
    })
}

/// Shows or hides a model in the picker, and saves the choice.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_send_model_shown(
    model: SendModel,
    shown: bool,
) -> std::result::Result<(), Error> {
    let config = koharu_config::load::<ShownModels>("send-models")?;
    let mut write = config.write()?;
    write.set(&model, shown);
    write.save()?;
    Ok(())
}

/// The model the picker starts on in Send and Ask, while it shows it; None starts on Send's own.
#[tauri::command]
#[specta::specta]
pub(crate) fn get_default_send_model() -> std::result::Result<Option<SendModel>, Error> {
    Ok(shown_models()?.default_model().cloned())
}

/// Makes `model`, with its effort, the one the picker starts on, and saves it.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_default_send_model(model: SendModel) -> std::result::Result<(), Error> {
    let config = koharu_config::load::<ShownModels>("send-models")?;
    let mut write = config.write()?;
    write.default = Some(model);
    write.save()?;
    Ok(())
}

fn shown_models() -> Result<ShownModels> {
    Ok(koharu_config::load::<ShownModels>("send-models")?
        .read()?
        .clone())
}

fn has_openrouter_key() -> Result<bool> {
    Ok(openrouter_key()?.is_some_and(|key| !key.trim().is_empty()))
}

/// An OpenRouter model outside Send's preselected ones, priced by OpenRouter's public list as they are.
fn openrouter_choice(model: String, name: String) -> SendChoice {
    SendChoice {
        model: SendModel {
            source: Source::OpenRouter,
            model,
            effort: None,
        },
        name,
    }
}

/// Every model upstream's LM Studio and OpenAI-compatible providers list on this PC, and every one
/// its LLM providers list on the user's keys: each lists none without its key. OpenRouter's are
/// Send's own list, and the translation services (DeepL, Google Cloud Translation, Caiyun) take no
/// prompt, so a Send can't run on them. A model Unsloth Studio lists twice while it's loaded is
/// here once, by the name that loads it.
async fn found_models() -> Result<(Vec<SendChoice>, Vec<SourceFailure>)> {
    let listed = Translator::models().await?;
    let mut choices = Vec::new();
    for model in listed.models {
        let Some(source) = send_source(model.provider) else {
            continue;
        };
        let Some(key) = model.model else { continue };
        choices.push(SendChoice {
            model: SendModel {
                source,
                model: key,
                effort: None,
            },
            name: model.name,
        });
    }
    let behind_compatible = choices
        .iter()
        .filter(|choice| choice.model.source == Source::Ollama)
        .map(|choice| choice.model.model.clone())
        .collect::<Vec<_>>();
    // A server that can't say what repeats still has its models listed.
    if !behind_compatible.is_empty()
        && let Ok(server) = local_server(Source::Ollama).await
        && let Ok(repeated) = server.repeated(&behind_compatible).await
    {
        choices.retain(|choice| {
            choice.model.source != Source::Ollama || !repeated.contains(&choice.model.model)
        });
    }
    let failed = listed
        .failed
        .into_iter()
        .filter_map(|failure| {
            Some(SourceFailure {
                source: send_source(failure.provider)?,
                error: failure.error,
            })
        })
        .collect();
    Ok((choices, failed))
}

/// The Send source an upstream provider's models come from. None for the ones Send doesn't take
/// models from: OpenRouter has Send's own listing, and the rest aren't chat models.
pub(crate) fn send_source(provider: Provider) -> Option<Source> {
    Some(match provider {
        Provider::LmStudio => Source::LmStudio,
        Provider::OpenAiCompatible => Source::Ollama,
        Provider::Gemini => Source::Gemini,
        Provider::OpenAi => Source::OpenAi,
        Provider::Claude => Source::Claude,
        Provider::Grok => Source::Grok,
        Provider::DeepSeek => Source::DeepSeek,
        Provider::MiniMax => Source::MiniMax,
        Provider::Local
        | Provider::OpenRouter
        | Provider::DeepL
        | Provider::GoogleCloudTranslation
        | Provider::Caiyun => return None,
    })
}

/// A local server as upstream's provider settings have it: its address and its optional key.
/// The `ollama` source is whatever answers at the OpenAI-compatible provider, which it asks.
pub(crate) async fn local_server(source: Source) -> Result<LocalServer> {
    let providers = ProvidersConfig::load()?.read()?.clone();
    let (base, secret) = match source {
        Source::LmStudio => (providers.lm_studio.base_url, "lm-studio"),
        Source::Ollama => (providers.openai_compatible.base_url, "openai-compatible"),
        _ => bail!("{source:?} isn't a server on this PC"),
    };
    let base = base.context("the provider has no base URL: set it in Settings, Providers")?;
    let key = koharu_secrets::get(secret)?.map(|key| key.expose_secret().to_owned());
    if source == Source::LmStudio {
        LocalServer::lm_studio(base.as_str(), key)
    } else {
        LocalServer::open_ai_compatible(base.as_str(), key).await
    }
}

/// Which server answers for a source on this PC, for the window to name it and to know whether it
/// can load and unload there. Free: it asks this PC.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_local_server(source: Source) -> std::result::Result<LocalKind, Error> {
    Ok(local_server(source).await?.kind())
}

/// What Send reads for itself: saved with Koharu's settings, beside the MCP server's, for every
/// series. The window shows and changes it but doesn't pass it in, so every Send honours it and a
/// cleared webview store can't turn it back on before a paid call.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(default)]
pub struct SendSettings {
    /// Whether the lines' who's who tags go out: spoken by, spoken to and talked about. Off, a
    /// line's tag is its type alone, and the tags stay on the lines.
    pub whos_who: bool,
}

impl SendSettings {
    fn config() -> Result<koharu_config::Config<Self>> {
        koharu_config::load("send")
    }

    pub(crate) fn load() -> Result<Self> {
        Ok(*Self::config()?.read()?)
    }

    /// The whole chapter as a Send under these settings sends it, with the characters and terms
    /// in `glossary`.
    fn chapter(
        self,
        series: &Series,
        glossary: &BTreeSet<String>,
        chapter: &str,
        blocks: &[ChapterBlock],
    ) -> Chapter {
        Chapter::new(series, glossary, chapter, blocks, self.whos_who)
    }
}

/// Send's saved settings, for Settings' Features page and Send's panel.
#[tauri::command]
#[specta::specta]
pub(crate) fn get_send_settings() -> std::result::Result<SendSettings, Error> {
    Ok(SendSettings::load()?)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn save_send_settings(
    settings: SendSettings,
) -> std::result::Result<SendSettings, Error> {
    let config = SendSettings::config()?;
    let mut write = config.write()?;
    *write = settings;
    write.save()?;
    Ok(settings)
}

/// The open chapter as Send sends it.
fn chapter_to_send(open: &OpenChapter, glossary: &BTreeSet<String>) -> Result<Chapter> {
    Ok(SendSettings::load()?.chapter(&open.series, glossary, &open.chapter, &open.blocks))
}

/// `model`'s prices, for an estimate: nothing on this PC. Free: it reads OpenRouter's public price
/// list, which prices the hosted APIs' models too, and calls no model.
pub(crate) async fn prices(model: &SendModel) -> Result<ModelInfo> {
    Ok(match model.source {
        Source::OpenRouter => {
            let mut client = OpenRouter::new(None, Budget::new(0.0))?;
            client.model_info(&model.model).await?
        }
        source if source.local() => LocalServer::model_info(&model.id()),
        source => {
            hosted(source, Budget::new(0.0))?
                .model_info(&model.id())
                .await
        }
    })
}

/// What one Send of the open chapter on `model`, with the characters and terms in `glossary`,
/// should cost before retries. Free: it calls no model.
#[tauri::command]
#[specta::specta]
pub(crate) async fn estimate_chapter_send(
    model: SendModel,
    glossary: BTreeSet<String>,
    project: State<'_, CurrentProject>,
) -> std::result::Result<Estimate, Error> {
    let open = open_chapter(&project).await?;
    let chapter = chapter_to_send(&open, &glossary)?;
    Ok(chapter.estimate(&prices(&model).await?, &model, &open.runs)?)
}

/// The OpenRouter key's spend this month, and its limit. Free: it calls no model.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_openrouter_spend() -> std::result::Result<KeyInfo, Error> {
    let client = OpenRouter::new(openrouter_key()?, Budget::new(0.0))?;
    Ok(client.key_info().await?)
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct SendDone {
    /// `<variant>/<run id>`, as in `send/20261022-080855`.
    pub run: String,
    /// The `stage1` run kept before this, the chapter's first Send.
    pub stage1: Option<String>,
    /// Why the cap stopped the run part way. Its calls are still in its run log.
    pub stopped: Option<String>,
    /// Why the last call got no reply, when that left lines without English.
    pub error: Option<String>,
    pub cost_usd: Option<f64>,
    #[specta(type = f64)]
    pub calls: usize,
    #[specta(type = f64)]
    pub translated: usize,
    #[specta(type = f64)]
    pub sent: usize,
    /// Characters and terms it sent.
    #[specta(type = f64)]
    pub glossary: usize,
}

/// The one Send slot: the running Send's control, for its Stop and its progress.
pub(crate) static SENDING: Mutex<Option<Arc<send::Control>>> = Mutex::new(None);

/// A running Send's progress, for the panel to tell a slow Send from a hung one.
#[derive(Clone, Debug, Serialize, Type)]
pub struct SendProgress {
    /// The calls that have ended.
    #[specta(type = f64)]
    pub calls: usize,
    /// The most calls a Send makes: the first, and a retry for lines that failed.
    pub most_calls: u32,
}

/// The running Send's progress, or None when no Send is running.
#[tauri::command]
#[specta::specta]
pub(crate) fn get_send_progress() -> Option<SendProgress> {
    SENDING.lock().as_ref().map(|control| SendProgress {
        calls: control.calls(),
        most_calls: cfmt::contract::MAX_ATTEMPTS,
    })
}

/// Stops the running Send at once, freeing the Send slot. The calls that ended stay in the run log.
/// Nothing happens when no Send is running.
#[tauri::command]
#[specta::specta]
pub(crate) fn stop_send() {
    if let Some(control) = SENDING.lock().as_ref() {
        control.stop();
    }
}

/// Sends the open chapter to `model`, with the characters and terms in `glossary`: on OpenRouter or
/// a hosted API's key, the paid call. The Chapter tab shows the
/// estimate first, and the user starts it with the cap they set. Refused before any call if the estimate
/// is over `cap_usd`, and stopped by the same cap during the run. On this PC it costs nothing.
/// Before the chapter's first Send, stage 1's text is kept as a run, and before every Send the tags
/// it sends are exported as the chapter's labels, for the harness. The English isn't written to
/// Koharu here: that's [`write_chapter_run`]. Whether the lines' who's who tags go out is
/// [`SendSettings`]'.
#[tauri::command]
#[specta::specta]
pub(crate) async fn send_chapter(
    cap_usd: f64,
    model: SendModel,
    glossary: BTreeSet<String>,
    project: State<'_, CurrentProject>,
) -> std::result::Result<SendDone, Error> {
    let control = take_send_slot(cap_usd)?;
    let _awake = koharu_runtime::keep_awake();
    let result = async {
        let open = open_chapter(&project).await?;
        let chapter = chapter_to_send(&open, &glossary)?;
        // Once the client is ready, so a missing key stops the Send before anything is kept.
        let prepare = || -> Result<Option<String>> {
            let stage1 = send::keep_stage1(&open.runs, &chapter, &open.blocks)?;
            labels::save(
                &open.dir,
                &labels::export(&open.snapshot, &open.series.series, &open.chapter)?,
            )?;
            Ok(stage1)
        };
        let (runs, cap) = (&open.runs, cap_usd);
        let (stage1, sent) = match model.source {
            Source::OpenRouter => {
                let mut client = OpenRouter::new(openrouter_key()?, Budget::new(cap))?;
                client.check_key()?;
                let info = client.model_info(&model.model).await?;
                let stage1 = prepare()?;
                let sent =
                    send::send(&mut client, &info, &model, cap, runs, &chapter, &control).await?;
                (stage1, sent)
            }
            source if !source.local() => {
                let mut client = hosted(source, Budget::new(cap))?;
                let info = client.model_info(&model.id()).await;
                let stage1 = prepare()?;
                let sent =
                    send::send(&mut client, &info, &model, cap, runs, &chapter, &control).await?;
                (stage1, sent)
            }
            source => {
                let mut client = local_server(source).await?;
                let info = LocalServer::model_info(&model.id());
                let stage1 = prepare()?;
                let sent =
                    send::send(&mut client, &info, &model, cap, runs, &chapter, &control).await?;
                (stage1, sent)
            }
        };
        let translation = sent.translation.as_ref();
        Ok::<_, anyhow::Error>(SendDone {
            cost_usd: translation.and_then(ChapterTranslation::cost_usd),
            calls: translation.map_or(0, |translation| translation.calls.len()),
            translated: translation.map_or(0, ChapterTranslation::translated),
            sent: chapter.lines.len(),
            glossary: chapter.glossary.len(),
            run: sent.run,
            stage1,
            stopped: sent.stopped,
            error: sent.error,
        })
    }
    .await;
    *SENDING.lock() = None;
    Ok(result?)
}

/// The one Send slot for a Send or an ask, refused while one runs.
pub(crate) fn take_send_slot(cap_usd: f64) -> Result<Arc<send::Control>> {
    if !(cap_usd > 0.0 && cap_usd.is_finite()) {
        return Err(anyhow!("the cap must be above $0"));
    }
    let mut slot = SENDING.lock();
    if slot.is_some() {
        return Err(anyhow!("a Send is already running"));
    }
    Ok(slot.insert(Arc::new(send::Control::default())).clone())
}

/// Where the editor's translate model runs, for the Load and Unload beside Run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TranslateHost {
    /// Inside Koharu, on its own runtime.
    Koharu,
    LmStudio,
    /// The rest are whatever answers at upstream's OpenAI-compatible provider, as for Send.
    Ollama,
    Unsloth,
    /// A server that doesn't say what it has loaded: nothing Koharu can load or unload.
    OpenAiCompatible,
    /// A hosted provider: nothing to load.
    Online,
}

impl From<LocalKind> for TranslateHost {
    fn from(kind: LocalKind) -> Self {
        match kind {
            LocalKind::LmStudio => Self::LmStudio,
            LocalKind::Ollama => Self::Ollama,
            LocalKind::Unsloth => Self::Unsloth,
            LocalKind::OpenAiCompatible => Self::OpenAiCompatible,
        }
    }
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct TranslateModel {
    pub host: TranslateHost,
    pub loaded: bool,
    /// The context it's loaded with, in tokens, when its server says.
    #[specta(type = Option<f64>)]
    pub context_length: Option<u64>,
    /// The second OCR engine the MCP server's `read_with` loaded, by name, which Unload frees too.
    pub second_engine: Option<String>,
}

/// A model server on the PC and the model picked on it.
type ServerModel = (LocalServer, String);

/// The translate model picked beside Run, and its server when it's on one: upstream's LM Studio
/// and OpenAI-compatible providers, at the addresses Send uses.
async fn translate_model() -> Result<(ModelSelection, TranslateHost, Option<ServerModel>)> {
    let selection = PipelineConfig::load()?.read()?.translation.model.clone();
    let source = match selection.provider {
        Provider::Local => return Ok((selection, TranslateHost::Koharu, None)),
        Provider::LmStudio => Source::LmStudio,
        Provider::OpenAiCompatible => Source::Ollama,
        _ => return Ok((selection, TranslateHost::Online, None)),
    };
    let model = selection
        .model
        .clone()
        .context("pick a model beside Run first")?;
    let server = local_server(source).await?;
    Ok((selection, server.kind().into(), Some((server, model))))
}

async fn translate_state(pipeline: &Pipeline, second: &SecondReading) -> Result<TranslateModel> {
    let (selection, host, server) = translate_model().await?;
    let (loaded, context_length) = match (&server, host) {
        (Some((server, model)), _) if server.kind().manages() => {
            let state = server.state(model).await?;
            (state.loaded, state.context_length)
        }
        (None, TranslateHost::Koharu) => (pipeline.translator().loaded(&selection), None),
        _ => (false, None),
    };
    Ok(TranslateModel {
        host,
        loaded,
        context_length,
        second_engine: second
            .loaded()
            .await
            .map(|model| second_reading::name(&model).to_owned()),
    })
}

/// The translate model beside Run: where it runs and whether it's loaded. Free: it asks this PC.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_translate_model(
    pipeline: State<'_, Pipeline>,
    second: State<'_, SecondReading>,
) -> std::result::Result<TranslateModel, Error> {
    Ok(translate_state(&pipeline, &second).await?)
}

/// Loads the translate model beside Run as Translate would load it for its first page: in Koharu,
/// or in LM Studio or Ollama with the server's default context.
#[tauri::command]
#[specta::specta]
pub(crate) async fn load_translate_model(
    pipeline: State<'_, Pipeline>,
    second: State<'_, SecondReading>,
) -> std::result::Result<TranslateModel, Error> {
    let (selection, _, server) = translate_model().await?;
    match server {
        Some((server, model)) => {
            server.load(&model, None).await?;
        }
        None => pipeline.translator().load_model(&selection).await?,
    }
    Ok(translate_state(&pipeline, &second).await?)
}

/// Unloads the translate model beside Run, and Koharu's own models with it (Detection, OCR and
/// Inpainting) and the MCP server's second OCR engine, so stage 1 or an agent leaves the GPU free
/// for a Send on this PC.
#[tauri::command]
#[specta::specta]
pub(crate) async fn unload_translate_model(
    pipeline: State<'_, Pipeline>,
    second: State<'_, SecondReading>,
) -> std::result::Result<TranslateModel, Error> {
    // Koharu's own models are freed even when the server's model can't be; its error then shows
    // as Run's errors do.
    if let Some(error) = unload_models(&pipeline, &second).await.server_error {
        return Err(anyhow!(error).into());
    }
    Ok(translate_state(&pipeline, &second).await?)
}

/// What [`unload_models`] freed.
#[derive(Serialize)]
pub(crate) struct Unloaded {
    /// The stages whose model Koharu had loaded. A busy stage keeps its model.
    pub stages: Vec<Stage>,
    /// The MCP server's second OCR engine.
    pub second_engine: Option<&'static str>,
    /// The translate model beside Run, when LM Studio or Ollama had it loaded.
    pub server_model: Option<String>,
    /// Why the translate model beside Run couldn't be unloaded on its server: the server didn't
    /// answer, say, or no model is picked beside Run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_error: Option<String>,
}

/// Unloads every model Koharu or its translate server holds for it: every stage's model, the
/// second OCR engine, and the translate model beside Run on its server. The window's Unload and
/// the MCP server's `unload` share it, so the two free the same models. Koharu's own go first and
/// always: a server that's stopped or set up wrong doesn't keep them on the GPU.
pub(crate) async fn unload_models(pipeline: &Pipeline, second: &SecondReading) -> Unloaded {
    let stages = Stage::ALL
        .into_iter()
        .filter(|&stage| pipeline.unload_model(stage))
        .collect();
    let second_engine = second.unload().await.as_ref().map(second_reading::name);
    let server = async {
        let (_, _, server) = translate_model().await?;
        let Some((server, model)) = server else {
            return Ok(None);
        };
        Ok::<_, anyhow::Error>(server.unload(&model).await?.then_some(model))
    };
    let (server_model, server_error) = match server.await {
        Ok(model) => (model, None),
        Err(error) => (None, Some(format!("{error:#}"))),
    };
    Unloaded {
        stages,
        second_engine,
        server_model,
        server_error,
    }
}

/// Whether a model on this PC is loaded in LM Studio or Ollama, and with what context. Free: it
/// asks the server.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_local_model(model: SendModel) -> std::result::Result<LocalModel, Error> {
    Ok(local_server(model.source).await?.state(&model.model).await?)
}

/// Whether the picker offers Off for `model`: its source says it can stop reasoning.
/// Free: it asks the server on this PC, or reads OpenRouter's public list, which the hosted APIs'
/// models are listed in too.
#[tauri::command]
#[specta::specta]
pub(crate) async fn send_model_turns_off(model: SendModel) -> std::result::Result<bool, Error> {
    Ok(if model.source.local() {
        local_server(model.source).await?.turns_off(&model.model).await?
    } else {
        prices(&model).await?.turns_off
    })
}

/// Loads a model on this PC: in LM Studio with `context` tokens, in Ollama with its own default.
#[tauri::command]
#[specta::specta]
pub(crate) async fn load_local_model(
    model: SendModel,
    context: u32,
) -> std::result::Result<LocalModel, Error> {
    Ok(local_server(model.source).await?
        .load(&model.model, Some(context.into()))
        .await?)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn unload_local_model(model: SendModel) -> std::result::Result<LocalModel, Error> {
    let server = local_server(model.source).await?;
    server.unload(&model.model).await?;
    Ok(server.state(&model.model).await?)
}

fn load_run(open: &OpenChapter, run: &str) -> Result<ChapterTranslation> {
    let (variant, run_id) = split_ref(run)?;
    open.runs
        .load(variant, run_id, &open.series.series, &open.chapter)
}

/// What writing `run` would do to the open chapter.
#[tauri::command]
#[specta::specta]
pub(crate) async fn plan_chapter_write(
    run: String,
    project: State<'_, CurrentProject>,
) -> std::result::Result<WritePlan, Error> {
    let open = open_chapter(&project).await?;
    Ok(writeback::plan(&open.blocks, &run, &load_run(&open, &run)?))
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct WriteDone {
    #[specta(type = f64)]
    pub written: usize,
    /// The history revision the write ends at: its Undo just this.
    pub revision: Revision,
    /// Lines the user typed that they ticked, so they were replaced.
    #[specta(type = f64)]
    pub typed: usize,
    /// Lines an agent wrote that he ticked.
    #[specta(type = f64)]
    pub agent: usize,
    /// Stale lines he ticked, so the run's English for their old Japanese was written.
    #[specta(type = f64)]
    pub stale: usize,
}

/// Writes `run`'s English into the open chapter as one undo step, with the lines Send skips
/// lettered as the write-back letters them. Lines the user typed or an agent wrote, and stale lines,
/// are kept unless their layers are in `overwrite`. The chapter is checked again in the same step:
/// stale lines and the checks after Write.
#[tauri::command]
#[specta::specta]
pub(crate) async fn write_chapter_run(
    run: String,
    overwrite: Vec<EntityId>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<WriteDone, Error> {
    Ok(write_run(&run, &overwrite, &desktop, &project, &canvas_channel).await?)
}

/// [`write_chapter_run`], for an ask's version too.
pub(crate) async fn write_run(
    run: &str,
    overwrite: &[EntityId],
    desktop: &Desktop,
    project: &CurrentProject,
    canvas_channel: &CanvasChannel,
) -> Result<WriteDone> {
    let translation = load_run(&open_chapter(project).await?, run)?;
    let (commit, page, done) = {
        let mut guard = project.project.lock().await;
        let project = guard.as_mut().context("no project is open")?;
        // Planned again under the lock, so nothing changes in between.
        let plan = writeback::plan(&send::blocks(&project.snapshot())?, run, &translation);
        let ticked = |line: &&WriteLine| overwrite.contains(&line.layer);
        let typed = plan.typed.iter().filter(ticked).collect::<Vec<_>>();
        let agent = plan.agent.iter().filter(ticked).collect::<Vec<_>>();
        let stale = plan.stale.iter().filter(ticked).collect::<Vec<_>>();
        let lines = plan
            .write
            .iter()
            .chain(typed.iter().copied())
            .chain(agent.iter().copied())
            .chain(stale.iter().copied())
            .collect::<Vec<&WriteLine>>();
        if lines.is_empty() {
            bail!("Koharu already holds everything {run} would write");
        }
        // The scene lets a producer replace only its own output, so what stage 1, the user or an agent
        // holds is removed first, and both commits are recorded as one undo step.
        let cause = Cause::user(format!("Write {run}"));
        let mut revisions = Vec::new();
        let release = writeback::release(&project.snapshot(), &lines)?;
        if !release.is_empty() {
            revisions.push(
                project
                    .session
                    .commit(release, &cause, Step::Off)
                    .await?
                    .revision,
            );
        }
        let written = match writeback::write(&project.snapshot(), &lines, run) {
            Ok(patch) => project
                .session
                .commit(patch, &cause, Step::With(revisions.clone()))
                .await
                .map_err(anyhow::Error::from),
            Err(error) => Err(error),
        };
        let commit = match written {
            Ok(commit) => commit,
            Err(error) => {
                if !revisions.is_empty() {
                    project.session.rollback(revisions, &cause).await?;
                }
                return Err(error);
            }
        };
        let checked = check_lines(project, None, &cause, Step::Join(commit.revision));
        let commit = match checked.await {
            Ok(checked) => checked.unwrap_or(commit),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the line checks failed");
                commit
            }
        };
        let done = WriteDone {
            written: lines.len(),
            revision: commit.revision,
            typed: typed.len(),
            agent: agent.len(),
            stale: stale.len(),
        };
        (commit, project.active_page(), done)
    };
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    canvas_channel.channel.publish(desktop.canvas_state());
    Ok(done)
}

#[cfg(test)]
mod tests {
    use cfmt::{send::ChapterBlock, series::Series, tags::Tags};
    use koharu_scene::EntityId;

    use super::SendSettings;

    #[tokio::test]
    async fn a_second_open_of_a_project_waits_for_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("ch01.khrproj");
        let first = koharu_scene::Session::create(&path).await.unwrap();
        let second = super::open_saved(&path);
        let close = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            drop(first);
        };
        let (second, ()) = tokio::join!(second, close);
        second.unwrap();
    }

    #[test]
    fn with_whos_who_off_the_chapter_built_for_send_has_no_whos_who_tags() {
        let series = Series::new("test", None);
        let mut tags = Tags::guess(Some("dev.koharu.text.dialogue"));
        tags.speaker = Some("unknown".into());
        tags.addressee = vec!["tomo".into()];
        tags.refers_to = vec!["hana".into()];
        let blocks = [ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page: 1,
            source: "トモ！".into(),
            held: None,
            tags,
        }];
        let glossary = Default::default();
        let tag = |settings: SendSettings| {
            settings.chapter(&series, &glossary, "ch01", &blocks).lines[0]
                .tag
                .clone()
        };

        // Off until it's turned on: a settings file with no `send` section leaves them out.
        assert!(!SendSettings::default().whos_who);
        assert_eq!(
            tag(SendSettings { whos_who: true }).as_deref(),
            Some("dialogue, unknown speaker; to: tomo; about: hana")
        );
        assert_eq!(tag(SendSettings::default()).as_deref(), Some("dialogue"));
    }
}
