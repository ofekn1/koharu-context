//! The series home's commands (the fork's own). The series store is the `cfmt`
//! crate. This module is the glue to Koharu: dialogs, chapter projects, and the editor.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use anyhow::{Context as _, Result, anyhow, ensure};
use cfmt::{
    backup::{self, BackedUp},
    cast_csv::{self, CastImport},
    series::{self, Chapter, Character, Deleting, Library, Series, Term},
    sfx::{self, Sfx},
};
use koharu_scene::{AssetInput, AssetMetadata, AssetRole, At, Cause, PageDraft, Step};
use serde::{Deserialize, Serialize};
use specta::Type;
use strum::{EnumMessage as _, IntoEnumIterator as _};
use tauri::{AppHandle, Manager as _, State, WebviewWindow, ipc::IpcResponse};
use tauri_runtime_cef::CefRuntime;
use walkdir::WalkDir;

use super::{
    Error, chapter, import,
    lifecycle::{PageImportSource, close_current_project, replace_project},
    project::{CurrentProject, Project, library_root},
};

const COVER_EDGE: u32 = 480;
pub(super) const COVER_FORMATS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

#[derive(Clone, Debug, Serialize, Type)]
pub struct SeriesSummary {
    pub id: String,
    pub title: String,
    #[specta(type = f64)]
    pub chapters: usize,
    /// Changes whenever the cover does, so the screen knows to load it again.
    pub cover: Option<String>,
    /// Why the series' `series.json` doesn't load.
    pub error: Option<String>,
    /// The name of the site the series is linked to, which the list shows only with the Gallery
    /// on.
    pub site: Option<String>,
    /// The series' page on its site, so the gallery knows a site's series is in Koharu.
    pub site_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct SeriesOverview {
    pub series: Series,
    pub folder: String,
    pub cover: Option<String>,
    pub chapters: Vec<ChapterState>,
    /// Entry ID, then chapter ID, to the lines it comes up in. Chapters where it doesn't are left out.
    pub appearances: BTreeMap<String, BTreeMap<String, u32>>,
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ChapterStep {
    /// Its project folder is gone.
    Missing,
    /// Its project didn't open: `error` says why.
    Unreadable,
    NoPages,
    /// Detect, OCR and translate, until every page is done.
    Stage1,
    /// Every page is through stage 1: `reviewed` of `lines` are checked. The character tags are
    /// optional, so the check is only what every Send needs.
    Checking,
    /// A Send run is written, and `done_lines` of `send_lines` are done.
    Writing,
    /// Every line Send sends is done: by a Send run, the user or an agent (`Held::done`).
    Written,
    /// Written, and every page with text has its cleanup.
    Lettered,
    /// Lettered, and its last export is of the chapter as it is now.
    Exported,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ChapterState {
    pub id: String,
    pub title: Option<String>,
    pub step: ChapterStep,
    #[specta(type = f64)]
    pub pages: usize,
    /// Pages through stage 1: every text block but the not_text ones has a translation, or Detect
    /// found no text.
    #[specta(type = f64)]
    pub stage1_pages: usize,
    /// Text blocks.
    #[specta(type = f64)]
    pub lines: usize,
    #[specta(type = f64)]
    pub reviewed: usize,
    /// Text blocks Send sends: Translate on, and not not_text.
    #[specta(type = f64)]
    pub send_lines: usize,
    /// Of those, the ones that are done (`Held::done`): written by a Send run, the user or an agent.
    #[specta(type = f64)]
    pub done_lines: usize,
    /// Pages with their cleanup, as upstream's Inpaint makes it, or with no text to clean.
    #[specta(type = f64)]
    pub cleaned_pages: usize,
    /// When its project was last saved, in Unix milliseconds.
    #[specta(type = Option<f64>)]
    pub edited: Option<u64>,
    /// Its copy of the series' fonts, None when they were never applied to it.
    pub fonts: Option<cfmt::font::TagFonts>,
    pub error: Option<String>,
}

/// A `series.json` picked to copy characters and terms from, such as the prototype's.
#[derive(Clone, Debug, Serialize, Type)]
pub struct SeriesImport {
    pub path: String,
    pub series: String,
    pub title: Option<String>,
    #[specta(type = f64)]
    pub characters: usize,
    #[specta(type = f64)]
    pub terms: usize,
}

#[derive(Type)]
#[specta(transparent)]
pub(crate) struct CoverBytes(#[specta(type = Vec<u8>)] pub(crate) Vec<u8>);

impl IpcResponse for CoverBytes {
    fn body(self) -> tauri::Result<tauri::ipc::InvokeResponseBody> {
        Ok(self.0.into())
    }
}

pub(crate) fn library() -> Result<Library> {
    Ok(Library::new(library_root()?.join("Series")))
}

/// Shown in the title bar, and the CBZ export's file name.
fn chapter_name(series: &Series, chapter: &Chapter) -> String {
    format!("{} {}", series.display_title(), chapter.id)
        .chars()
        .map(|character| {
            if character.is_control() || r#"<>:"/\|?*"#.contains(character) {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .trim_end_matches(['.', ' '])
        .to_owned()
}

fn modified(path: &Path) -> Option<u64> {
    let time = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

fn cover_version(library: &Library, series: &Series) -> Option<String> {
    let path = library.cover(series).ok()??;
    Some(format!("{}:{}", series.cover.as_deref()?, modified(&path)?))
}

pub(super) fn clean(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn list_series() -> std::result::Result<Vec<SeriesSummary>, Error> {
    let library = library()?;
    Ok(library
        .list()?
        .into_iter()
        .map(|listed| match listed.series {
            Ok(series) => SeriesSummary {
                id: listed.id,
                title: series.display_title().to_owned(),
                chapters: series.chapters.len(),
                cover: cover_version(&library, &series),
                error: None,
                site: super::gallery::site_name(&series),
                site_url: series.site_url.clone(),
            },
            Err(error) => SeriesSummary {
                title: listed.id.clone(),
                id: listed.id,
                chapters: 0,
                cover: None,
                error: Some(format!("{error:#}")),
                site: None,
                site_url: None,
            },
        })
        .collect())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_series(
    id: String,
    project: State<'_, CurrentProject>,
) -> std::result::Result<SeriesOverview, Error> {
    // The chapter open in the editor holds its project's lock, so it's read from the editor's
    // snapshot instead, as the Chapter tab's Glossary shows it.
    let open = {
        let project = project.project.lock().await;
        project.as_ref().and_then(|project| {
            let (series, chapter) = chapter::chapter_of(project.session.project_id())?;
            (series == id).then(|| (chapter, project.snapshot()))
        })
    };
    let library = library()?;
    let series = library.restore_chapters(&id)?;
    let exported = cfmt::export::read(&library, &id).unwrap_or_else(|error| {
        tracing::warn!(error = %format!("{error:#}"), "the export record didn't read");
        BTreeMap::new()
    });
    let mut chapters = Vec::new();
    let mut appearances: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    for chapter in &series.chapters {
        let snapshot = open
            .as_ref()
            .filter(|(open, _)| *open == chapter.id)
            .map(|(_, snapshot)| snapshot);
        let current =
            |revision| cfmt::export::is_current(&library, &id, &exported, &chapter.id, revision);
        let (state, lines) = chapter_state(&library, &series, chapter, snapshot, &current).await;
        let lines = lines
            .iter()
            .map(|line| series::Line {
                source: &line.source,
                tagged: line.tagged.iter().map(String::as_str).collect(),
            })
            .collect::<Vec<_>>();
        for (entry, count) in series::appearances(&series, &lines) {
            if count > 0 {
                appearances
                    .entry(entry)
                    .or_default()
                    .insert(chapter.id.clone(), count);
            }
        }
        chapters.push(state);
    }
    chapters.sort_by(|left, right| alphanumeric_sort::compare_str(&left.id, &right.id));
    Ok(SeriesOverview {
        folder: library.dir(&id)?.display().to_string(),
        cover: cover_version(&library, &series),
        series,
        chapters,
        appearances,
    })
}

/// A line's Japanese and the characters its tags name, for "Comes up in".
struct ChapterLine {
    source: String,
    tagged: Vec<String>,
}

/// How far a chapter has come, read from its project, or from `open`, the editor's snapshot when
/// it's the open chapter, and its lines. `exported` says whether its last export is of a revision.
async fn chapter_state(
    library: &Library,
    series: &Series,
    chapter: &Chapter,
    open: Option<&koharu_scene::Snapshot>,
    exported: &(dyn Fn(u64) -> bool + Sync),
) -> (ChapterState, Vec<ChapterLine>) {
    let mut state = ChapterState {
        id: chapter.id.clone(),
        title: chapter.title.clone(),
        step: ChapterStep::Missing,
        pages: 0,
        stage1_pages: 0,
        lines: 0,
        reviewed: 0,
        send_lines: 0,
        done_lines: 0,
        cleaned_pages: 0,
        edited: None,
        fonts: None,
        error: None,
    };
    let path = match library.project_path(series, chapter) {
        Ok(path) if path.is_dir() => path,
        Ok(_) => return (state, Vec::new()),
        Err(error) => {
            state.step = ChapterStep::Unreadable;
            state.error = Some(format!("{error:#}"));
            return (state, Vec::new());
        }
    };
    state.edited = ["state-a.khr", "state-b.khr"]
        .into_iter()
        .filter_map(|file| modified(&path.join(file)))
        .max();
    let read = match open {
        Some(snapshot) => read_snapshot(snapshot, &mut state, exported),
        None => read_chapter(&path, &mut state, exported).await,
    };
    match read {
        Ok(lines) => (state, lines),
        Err(error) => {
            state.step = ChapterStep::Unreadable;
            state.error = Some(format!("{error:#}"));
            (state, Vec::new())
        }
    }
}

async fn read_chapter(
    path: &Path,
    state: &mut ChapterState,
    exported: &(dyn Fn(u64) -> bool + Sync),
) -> Result<Vec<ChapterLine>> {
    // Opening takes the project's lock until the session drops, at the end of this function.
    let session = koharu_scene::Session::open(path)
        .await
        .with_context(|| format!("failed to open {}", path.display()))?;
    read_snapshot(&session.snapshot(), state, exported)
}

fn read_snapshot(
    snapshot: &koharu_scene::Snapshot,
    state: &mut ChapterState,
    exported: &(dyn Fn(u64) -> bool + Sync),
) -> Result<Vec<ChapterLine>> {
    // The chapter's text blocks as Send reads them, numbered by page from 1.
    let blocks = cfmt::send::blocks(snapshot)?;
    let pages = Project::pages(snapshot)?;
    state.pages = pages.len();
    state.fonts = cfmt::font::copy(snapshot)?;
    for (index, summary) in pages.iter().enumerate() {
        let number = index as u32 + 1;
        let mut texts = blocks
            .iter()
            .filter(|block| block.page == number)
            .peekable();
        let cleaned = texts.peek().is_none() || cfmt::add_block::cleaned(snapshot, summary.id)?;
        state.cleaned_pages += usize::from(cleaned);
        // A not_text block needs no translation: Send's write clears it.
        let done = if texts.peek().is_none() {
            !Project::page(snapshot, summary.id)?.regions.is_empty()
        } else {
            texts.all(|block| {
                block.tags.block_type == cfmt::tags::BlockType::NotText
                    || block
                        .held
                        .as_ref()
                        .is_some_and(|held| !held.text.trim().is_empty())
            })
        };
        state.stage1_pages += usize::from(done);
    }
    state.lines = blocks.len();
    state.reviewed = blocks.iter().filter(|block| block.tags.reviewed).count();
    let sent = blocks.iter().filter(|block| block.sent());
    state.send_lines = sent.clone().count();
    state.done_lines = sent
        .filter(|block| block.held.as_ref().is_some_and(cfmt::send::Held::done))
        .count();
    // Writing starts with a Send run's English, so a line typed during review leaves the chapter
    // on Checking.
    let written = blocks
        .iter()
        .any(|block| block.held.as_ref().is_some_and(cfmt::send::Held::sent));
    let sources = blocks
        .into_iter()
        .map(|block| ChapterLine {
            tagged: block
                .tags
                .characters()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            source: block.source,
        })
        .collect();
    state.step = if state.pages == 0 {
        ChapterStep::NoPages
    } else if state.send_lines > 0 && state.done_lines == state.send_lines {
        ChapterStep::Written
    } else if written {
        ChapterStep::Writing
    } else if state.stage1_pages < state.pages {
        ChapterStep::Stage1
    } else {
        ChapterStep::Checking
    };
    if matches!(state.step, ChapterStep::Written) && state.cleaned_pages == state.pages {
        state.step = if exported(snapshot.revision().get()) {
            ChapterStep::Exported
        } else {
            ChapterStep::Lettered
        };
    }
    Ok(sources)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn pick_series_file(
    window: WebviewWindow<CefRuntime>,
) -> std::result::Result<Option<SeriesImport>, Error> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("series.json", &["json"])
        .set_parent(&window)
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    let series = read_series_file(&path)?;
    Ok(Some(SeriesImport {
        path: path.display().to_string(),
        series: series.series,
        title: series.title,
        characters: series.characters.len(),
        terms: series.terms.len(),
    }))
}

fn read_series_file(path: &Path) -> Result<Series> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    Series::from_json(&text).with_context(|| format!("{} isn't a series.json", path.display()))
}

/// Makes a series folder. `copy_from` is a `series.json` whose characters and terms it starts with.
#[tauri::command]
#[specta::specta]
pub(crate) async fn create_series(
    title: String,
    id: String,
    copy_from: Option<String>,
) -> std::result::Result<String, Error> {
    let title = clean(Some(title)).context("the series needs a title")?;
    let id = id.trim().to_owned();
    let mut series = Series::new(&id, Some(title));
    if let Some(path) = copy_from {
        let source = read_series_file(Path::new(&path))?;
        series.characters = source.characters;
        series.terms = source.terms;
    }
    library()?.create(&series)?;
    Ok(id)
}

/// Saves the series' title, the header's Title dialog's. Its notes stay as saved.
#[tauri::command]
#[specta::specta]
pub(crate) async fn save_series_title(id: String, title: String) -> std::result::Result<(), Error> {
    let title = clean(Some(title)).context("the series needs a title")?;
    library()?.update(&id, |series| {
        series.title = Some(title);
        Ok(())
    })?;
    Ok(())
}

/// Saves Series notes' fields: the summary, personal notes (`synopsis`), translation notes
/// (`notes`) and style rules. The title stays as saved.
#[tauri::command]
#[specta::specta]
pub(crate) async fn save_series_notes(
    id: String,
    summary: Option<String>,
    synopsis: Option<String>,
    notes: Option<String>,
    style: Option<String>,
) -> std::result::Result<(), Error> {
    library()?.update(&id, |series| {
        series.summary = clean(summary);
        series.synopsis = clean(synopsis);
        series.notes = clean(notes);
        series.style = clean(style);
        Ok(())
    })?;
    Ok(())
}

/// Saves the series' fonts per tag. No chapter changes: each keeps its own copy until the fonts are
/// applied in it.
#[tauri::command]
#[specta::specta]
pub(crate) async fn set_series_fonts(
    id: String,
    fonts: cfmt::font::TagFonts,
) -> std::result::Result<(), Error> {
    library()?.update(&id, |series| {
        series.fonts = fonts;
        Ok(())
    })?;
    Ok(())
}

/// Turns on or off sending the series' summary, translation notes and style rules with every Send.
#[tauri::command]
#[specta::specta]
pub(crate) async fn set_series_text_sent(id: String, on: bool) -> std::result::Result<(), Error> {
    library()?.update(&id, |series| {
        series.send_series_text = on;
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn save_series_cast(
    id: String,
    characters: Vec<Character>,
    terms: Vec<Term>,
) -> std::result::Result<(), Error> {
    library()?.update(&id, |series| {
        series.characters = characters;
        series.terms = terms;
        Ok(())
    })?;
    Ok(())
}

/// The SFX glossary shared by every series.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_sfx_glossary() -> std::result::Result<Vec<Sfx>, Error> {
    Ok(sfx::load(&library()?)?)
}

/// Saves the SFX glossary, keeping the old file in `.backup\`.
#[tauri::command]
#[specta::specta]
pub(crate) async fn save_sfx_glossary(sfx: Vec<Sfx>) -> std::result::Result<(), Error> {
    Ok(sfx::save(&library()?, sfx)?)
}

/// Remembers a word the name scan listed as *Not a name*, so no chapter lists it again.
#[tauri::command]
#[specta::specta]
pub(crate) async fn add_series_not_name(
    id: String,
    word: String,
) -> std::result::Result<(), Error> {
    let word = word.trim().to_owned();
    if word.is_empty() {
        return Err(anyhow!("no word to remember").into());
    }
    library()?.update(&id, |series| {
        if !series.not_names.contains(&word) {
            series.not_names.push(word);
        }
        Ok(())
    })?;
    Ok(())
}

/// Picks where Characters & Terms' CSV goes and writes it. Its path, or None when cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn export_series_csv(
    id: String,
    window: WebviewWindow<CefRuntime>,
) -> std::result::Result<Option<String>, Error> {
    let series = library()?.load(&id)?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("CSV", &["csv"])
        // The ID, not the title: a title may hold characters a file name can't, such as ':'.
        .set_file_name(format!("{} characters and terms.csv", series.series))
        .set_parent(&window)
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    std::fs::write(&path, cast_csv::export(&series))
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

/// Picks a CSV file and reads it against the series' Characters & Terms: what saving it
/// would change. Nothing is saved yet; `save_series_cast` saves it. None when cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn read_series_csv(
    id: String,
    window: WebviewWindow<CefRuntime>,
) -> std::result::Result<Option<CastImport>, Error> {
    let series = library()?.load(&id)?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("CSV", &["csv"])
        .set_parent(&window)
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let read = cast_csv::import(&series, &text)
        .with_context(|| format!("{} isn't a Characters & Terms CSV", path.display()))?;
    Ok(Some(read))
}

/// Picks an image and copies it into the series folder as its cover. False when cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn pick_series_cover(
    id: String,
    window: WebviewWindow<CefRuntime>,
) -> std::result::Result<bool, Error> {
    let library = library()?;
    library.load(&id)?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Images", &COVER_FORMATS)
        .set_parent(&window)
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    let image = file.path().to_owned();
    tokio_rayon::spawn(move || image::open(&image).map(|_| ()))
        .await
        .context("the cover isn't an image this app can read")?;
    library.set_cover(&id, file.path())?;
    Ok(true)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_series_cover(id: String) -> std::result::Result<CoverBytes, Error> {
    let library = library()?;
    let series = library.load(&id)?;
    let path = library
        .cover(&series)?
        .with_context(|| format!("{} has no cover", series.display_title()))?;
    let bytes = tokio_rayon::spawn(move || -> Result<Vec<u8>> {
        let image = image::open(&path)
            .with_context(|| format!("failed to read {}", path.display()))?
            .thumbnail(COVER_EDGE, COVER_EDGE)
            .to_rgba8();
        let encoder = webp::Encoder::from_rgba(image.as_raw(), image.width(), image.height());
        Ok(encoder.encode(85.0).to_vec())
    })
    .await?;
    Ok(CoverBytes(bytes))
}

/// The page files picked in a dialog, filtered as upstream's `import` does. None when cancelled.
async fn pick_pages(
    window: &WebviewWindow<CefRuntime>,
    source: PageImportSource,
) -> Result<Option<Vec<PathBuf>>> {
    let extensions = import::Format::iter()
        .flat_map(|format| format.get_serializations())
        .collect::<Vec<_>>();
    let dialog = rfd::AsyncFileDialog::new()
        .add_filter("Images, archives, and PDF", &extensions)
        .set_parent(window);
    let files = match source {
        PageImportSource::Files => dialog.pick_files().await.map(|files| {
            files
                .into_iter()
                .map(|file| file.path().to_owned())
                .collect::<Vec<_>>()
        }),
        PageImportSource::Folder => dialog
            .pick_folder()
            .await
            .map(|folder| page_files(folder.path())),
    };
    if files.as_ref().is_some_and(Vec::is_empty) {
        return Err(anyhow!("no supported images were found in the selection"));
    }
    Ok(files)
}

/// Every file in `folder` and its subfolders that upstream's `import` reads.
fn page_files(folder: &Path) -> Vec<PathBuf> {
    WalkDir::new(folder)
        .follow_links(false)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .filter(|path| importable(path))
        .collect()
}

fn importable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.parse::<import::Format>().is_ok())
}

/// The pages of `files`, read as upstream's `import` reads them.
async fn import_files(files: Vec<PathBuf>) -> Result<Vec<import::Page>> {
    tokio_rayon::spawn(move || import::import(files)).await
}

/// Makes the chapter's project inside the series with `pages` and adds it to `series.json`. A
/// failure takes both back out.
pub(super) async fn add_chapter(
    library: &Library,
    series: &str,
    chapter: Chapter,
    pages: Vec<import::Page>,
) -> Result<(Chapter, Project)> {
    let (relative, path) = library.new_project_path(&library.load(series)?, &chapter.id)?;
    let chapter = Chapter {
        project: relative,
        ..chapter
    };
    let added = library.update(series, |series| {
        series.chapters.push(chapter.clone());
        Ok(())
    })?;
    let name = chapter_name(&added, &chapter);
    match create_chapter_project(name, path.clone(), pages, &added.fonts).await {
        Ok(project) => Ok((chapter, project)),
        Err(error) => {
            // The project is dropped by now, so its lock is free and the half-made folder can go.
            std::fs::remove_dir_all(&path).ok();
            library.update(series, |series| {
                series.chapters.retain(|listed| listed.id != chapter.id);
                Ok(())
            })?;
            Err(error)
        }
    }
}

/// A new project with the pages in it, as upstream's `import` adds them, and its copy of the
/// series' fonts. Not an undo step: the chapter starts with its pages and fonts.
async fn create_chapter_project(
    name: String,
    path: PathBuf,
    pages: Vec<import::Page>,
    fonts: &cfmt::font::TagFonts,
) -> Result<Project> {
    let mut project = Project::create(name, path).await?;
    let source = AssetRole::new("source")?;
    let patch = project.snapshot().patch(|edit| {
        for imported in pages {
            let page = edit.add_page(
                PageDraft::new(
                    imported.name,
                    f64::from(imported.width),
                    f64::from(imported.height),
                ),
                At::End,
            )?;
            edit.set_asset(
                page,
                &source,
                AssetInput::new(
                    imported.bytes,
                    imported.format.to_mime_type(),
                    AssetMetadata {
                        width: Some(imported.width),
                        height: Some(imported.height),
                        attributes: Default::default(),
                    },
                ),
            )?;
        }
        if !fonts.is_empty() {
            edit.set_project(&cfmt::font::ChapterFonts {
                fonts: fonts.clone(),
            })?;
        }
        Ok(())
    })?;
    // A new chapter's pages: the start of its history, not a step to undo.
    project
        .session
        .commit(patch, &Cause::user("Import pages"), Step::Off)
        .await?;
    project.reconcile_page();
    Ok(project)
}

/// Picks the pages, makes the chapter's project inside the series, imports the pages and opens it.
/// False when the dialog is cancelled, and then nothing is made.
#[tauri::command]
#[specta::specta]
pub(crate) async fn add_series_chapter(
    series: String,
    chapter: String,
    title: Option<String>,
    source: PageImportSource,
    window: WebviewWindow<CefRuntime>,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<bool, Error> {
    let library = library()?;
    let chapter = Chapter {
        id: chapter.trim().to_owned(),
        title: clean(title),
        project: String::new(),
        site_url: None,
    };
    // Checked before the dialog, so a taken ID doesn't cost a pick.
    library.new_project_path(&library.load(&series)?, &chapter.id)?;
    let Some(files) = pick_pages(&window, source).await? else {
        return Ok(false);
    };
    let pages = import_files(files).await?;
    let (chapter, project) = add_chapter(&library, &series, chapter, pages).await?;
    open_added(&handle, &series, &chapter, project).await?;
    Ok(true)
}

/// Opens a chapter just added, as the editor's project.
pub(super) async fn open_added(
    handle: &AppHandle<CefRuntime>,
    series: &str,
    chapter: &Chapter,
    project: Project,
) -> Result<()> {
    chapter::opened(project.session.project_id(), series, &chapter.id);
    replace_project(handle, project).await
}

/// A chapter a batch would add, as the preview lists it.
#[derive(Clone, Debug, Serialize, Type)]
pub struct BatchChapter {
    /// The ID guessed from its name, which the preview can change. Empty when its name has no
    /// number.
    pub id: String,
    /// Its folder's or file's name.
    pub name: String,
    pub source: String,
}

/// Picks several chapters at once: every subfolder with pages, archive and PDF in a folder,
/// or the archives and PDFs picked as files. Each is one chapter, in ID order, with an ID
/// guessed from its name. Nothing is made yet. None when the dialog is cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn pick_chapter_batch(
    source: PageImportSource,
    window: WebviewWindow<CefRuntime>,
) -> std::result::Result<Option<Vec<BatchChapter>>, Error> {
    let dialog = rfd::AsyncFileDialog::new().set_parent(&window);
    let picked = match source {
        PageImportSource::Files => {
            let Some(files) = dialog
                .add_filter("Archives and PDF", &BATCH_FILES)
                .pick_files()
                .await
            else {
                return Ok(None);
            };
            files
                .into_iter()
                .map(|file| file.path().to_owned())
                .collect::<Vec<_>>()
        }
        PageImportSource::Folder => {
            let Some(folder) = dialog.pick_folder().await else {
                return Ok(None);
            };
            let entries = std::fs::read_dir(folder.path())
                .with_context(|| format!("failed to read {}", folder.path().display()))?;
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    if path.is_dir() {
                        !page_files(path).is_empty()
                    } else {
                        path.extension().is_some_and(|extension| {
                            BATCH_FILES
                                .iter()
                                .any(|batch| extension.eq_ignore_ascii_case(batch))
                        })
                    }
                })
                .collect::<Vec<_>>()
        }
    };
    if picked.is_empty() {
        return Err(anyhow!("no chapters were found in the selection").into());
    }
    let mut chapters = picked
        .into_iter()
        .map(|path| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let stem = if path.is_dir() {
                name.clone()
            } else {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            BatchChapter {
                id: series::chapter_id_from_name(&stem).unwrap_or_default(),
                name,
                source: path.display().to_string(),
            }
        })
        .collect::<Vec<_>>();
    // By ID, as the series home lists chapters, and by name where no ID was guessed.
    chapters.sort_by(|left, right| {
        left.id
            .is_empty()
            .cmp(&right.id.is_empty())
            .then_with(|| alphanumeric_sort::compare_str(&left.id, &right.id))
            .then_with(|| alphanumeric_sort::compare_str(&left.name, &right.name))
    });
    Ok(Some(chapters))
}

/// The files that are each a chapter of their own in a batch. A loose image is a page, not one.
const BATCH_FILES: [&str; 4] = ["cbz", "zip", "rar", "pdf"];

#[derive(Clone, Debug, Deserialize, Type)]
pub struct BatchAdd {
    pub id: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct BatchAdded {
    pub id: String,
    /// Why it wasn't added, when it wasn't.
    pub error: Option<String>,
}

/// Adds the previewed chapters in order, without opening them. Every ID is checked before
/// anything is made; after that, a chapter that fails is taken back out and the rest go on.
#[tauri::command]
#[specta::specta]
pub(crate) async fn add_series_chapters(
    series: String,
    chapters: Vec<BatchAdd>,
) -> std::result::Result<Vec<BatchAdded>, Error> {
    let library = library()?;
    let loaded = library.load(&series)?;
    let mut ids = std::collections::BTreeSet::new();
    for chapter in &chapters {
        let id = chapter.id.trim();
        if !ids.insert(id) {
            return Err(anyhow!("{id} is in the batch twice").into());
        }
        library.new_project_path(&loaded, id)?;
    }
    // Added by ID, so `series.json` lists them as the series home does.
    let mut chapters = chapters;
    chapters.sort_by(|left, right| alphanumeric_sort::compare_str(left.id.trim(), right.id.trim()));
    let mut added = Vec::new();
    for BatchAdd { id, source } in chapters {
        let id = id.trim().to_owned();
        let source = PathBuf::from(source);
        let files = if source.is_dir() {
            page_files(&source)
        } else {
            vec![source]
        };
        let chapter = Chapter {
            id: id.clone(),
            title: None,
            project: String::new(),
            site_url: None,
        };
        // Each project is dropped as soon as it's made: the chapters aren't opened.
        let made = async {
            let pages = import_files(files).await?;
            add_chapter(&library, &series, chapter, pages).await
        };
        let error = made.await.err().map(|error| format!("{error:#}"));
        if let Some(error) = &error {
            tracing::warn!(chapter = %id, %error, "a batch chapter wasn't added");
        }
        added.push(BatchAdded { id, error });
    }
    Ok(added)
}

/// Moves a project from upstream's project list into the series as a chapter, and opens it.
#[tauri::command]
#[specta::specta]
pub(crate) async fn move_project_to_series(
    series: String,
    chapter: String,
    title: Option<String>,
    project: String,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<(), Error> {
    let opened = move_project(&series, &chapter, title, &project, &handle).await?;
    chapter::opened(opened.session.project_id(), &series, chapter.trim());
    replace_project(&handle, opened).await?;
    Ok(())
}

async fn move_project(
    series: &str,
    chapter: &str,
    title: Option<String>,
    project: &str,
    handle: &AppHandle<CefRuntime>,
) -> Result<Project> {
    ensure!(
        !project.is_empty() && Path::new(&project).file_name() == Some(project.as_ref()),
        "{project:?} isn't a project in the project list"
    );
    let open = handle
        .state::<CurrentProject>()
        .project
        .lock()
        .await
        .is_some();
    ensure!(!open, "close the open project first");
    let library = library()?;
    let source = library_root()?.join(format!("{project}.khrproj"));
    ensure!(
        source.is_dir(),
        "the project {project:?} isn't in the project list"
    );
    let chapter_id = chapter.trim().to_owned();
    let (relative, path) = library.new_project_path(&library.load(series)?, &chapter_id)?;
    std::fs::create_dir_all(path.parent().context("a chapter path has no folder")?)?;
    std::fs::rename(&source, &path)
        .with_context(|| format!("failed to move {} to {}", source.display(), path.display()))?;
    let chapter = Chapter {
        id: chapter_id,
        title: clean(title),
        project: relative,
        site_url: None,
    };
    let added = library.update(series, |series| {
        series.chapters.push(chapter.clone());
        Ok(())
    });
    let added = match added {
        Ok(added) => added,
        Err(error) => {
            std::fs::rename(&path, &source).ok();
            return Err(error);
        }
    };
    Project::open(chapter_name(&added, &chapter), path).await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn open_series_chapter(
    series: String,
    chapter: String,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<(), Error> {
    let mut opened = open_chapter(&series, &chapter).await?;
    chapter::opened(opened.session.project_id(), &series, &chapter);
    // The line checks: what changed outside a hand edit, such as Japanese from a re-run
    // of OCR or a glossary entry's English, shows on open.
    let cause = koharu_scene::Cause::user("Check lines");
    if let Err(error) =
        chapter::check_lines(&mut opened, None, &cause, koharu_scene::Step::Own).await
    {
        tracing::warn!(error = %format!("{error:#}"), "the line checks failed on open");
    }
    replace_project(&handle, opened).await?;
    Ok(())
}

/// The runs and labels a delete takes: the chapter's, or the whole series' with `chapter` None.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_series_deleting(
    series: String,
    chapter: Option<String>,
) -> std::result::Result<Deleting, Error> {
    Ok(library()?.deleting(&series, chapter.as_deref())?)
}

/// Moves the chapter's project to the Recycle Bin and takes it out of the series, closing it first
/// if it's open. Its runs and labels go too only `with_runs`.
#[tauri::command]
#[specta::specta]
pub(crate) async fn delete_series_chapter(
    series: String,
    chapter: String,
    with_runs: bool,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<(), Error> {
    close_if_open(&handle, &series, Some(&chapter)).await?;
    let library = library()?;
    tokio::task::spawn_blocking(move || library.delete_chapter(&series, &chapter, with_runs))
        .await
        .context("chapter deletion task failed")??;
    Ok(())
}

/// Changes a chapter's title, and its ID when `id` differs, which moves its project, runs, labels
/// and export. The chapter is closed first if it's open.
#[tauri::command]
#[specta::specta]
pub(crate) async fn rename_series_chapter(
    series: String,
    chapter: String,
    id: String,
    title: Option<String>,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<(), Error> {
    close_if_open(&handle, &series, Some(&chapter)).await?;
    let library = library()?;
    let id = id.trim().to_owned();
    tokio::task::spawn_blocking(move || {
        library.rename_chapter(&series, &chapter, &id, clean(title))
    })
    .await
    .context("chapter rename task failed")??;
    Ok(())
}

/// Moves the whole series folder to the Recycle Bin, closing its chapter first if one is open.
#[tauri::command]
#[specta::specta]
pub(crate) async fn delete_series(
    series: String,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<(), Error> {
    close_if_open(&handle, &series, None).await?;
    let library = library()?;
    tokio::task::spawn_blocking(move || library.delete(&series))
        .await
        .context("series deletion task failed")??;
    Ok(())
}

/// Picks where the zip goes and backs the whole series up, first closing its chapter if one is
/// open, so every file is as last saved. None when the dialog is cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn back_up_series(
    series: String,
    window: WebviewWindow<CefRuntime>,
    handle: AppHandle<CefRuntime>,
) -> std::result::Result<Option<BackedUp>, Error> {
    let library = library()?;
    library.load(&series)?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Zip", &["zip"])
        .set_file_name(backup::file_name(&series))
        .set_parent(&window)
        .save_file()
        .await
    else {
        return Ok(None);
    };
    close_if_open(&handle, &series, None).await?;
    let zip = file.path().to_owned();
    let backed_up = tokio::task::spawn_blocking(move || backup::back_up(&library, &series, &zip))
        .await
        .context("series backup task failed")??;
    Ok(Some(backed_up))
}

/// Picks a backup and puts its series back as a new series. Its ID, or None when cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn restore_series(
    window: WebviewWindow<CefRuntime>,
) -> std::result::Result<Option<String>, Error> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Series backup", &["zip"])
        .set_parent(&window)
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let library = library()?;
    let zip = file.path().to_owned();
    let id = tokio::task::spawn_blocking(move || backup::restore(&library, &zip))
        .await
        .context("series restore task failed")??;
    Ok(Some(id))
}

/// Closes the editor's project if it's the chapter, or with `chapter` None any of the series'.
async fn close_if_open(
    handle: &AppHandle<CefRuntime>,
    series: &str,
    chapter: Option<&str>,
) -> Result<()> {
    let open = handle
        .state::<CurrentProject>()
        .project
        .lock()
        .await
        .as_ref()
        .and_then(|project| chapter::chapter_of(project.session.project_id()))
        .is_some_and(|(open_series, open_chapter)| {
            open_series == series && chapter.is_none_or(|chapter| chapter == open_chapter)
        });
    if open {
        close_current_project(handle).await?;
    }
    Ok(())
}

async fn open_chapter(series: &str, chapter: &str) -> Result<Project> {
    let library = library()?;
    let series = library.load(series)?;
    let chapter = series.chapter(chapter)?;
    let path = library.project_path(&series, chapter)?;
    ensure!(
        path.is_dir(),
        "chapter {}'s project is missing: {}",
        chapter.id,
        path.display()
    );
    Project::open(chapter_name(&series, chapter), path).await
}
