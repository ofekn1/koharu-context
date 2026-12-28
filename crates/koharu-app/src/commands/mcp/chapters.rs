//! The Chapters group: the series, their glossaries and text and their chapters, opening one, and
//! reading and looking at the open chapter and its history. `view_page` takes upstream's place, with
//! the original art as well as the lettered page, and each block's box drawn with its number. The
//! history tools only read ([`cfmt::history`]): restoring stays the user's.

use anyhow::{Context as _, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cfmt::{
    agent,
    cast_edit::{self, CharacterEdit, TermEdit},
    history,
    series::{Category, Gender},
};
use image::RgbaImage;
use koharu_agent::Invocation;
use koharu_desktop::Desktop;
use koharu_scene::{Cause, EntityId, Revision, Snapshot};
use rmcp::model::JsonObject;
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{
    Definition, Group, Kind, Outcome,
    editing::{entity, parse},
    fonts, ids,
};
use crate::commands::{
    ChannelExt as _, chapter,
    lifecycle::SeriesChannel,
    output,
    project::{CurrentProject, Project},
    second_reading, series,
};

/// The longest side of a page picture, as upstream's `view_page` renders it.
const PICTURE: u32 = 1024;

pub(super) fn definitions() -> Vec<Definition> {
    vec![
        definition::<ListSeries>(
            "list_series",
            Kind::Read,
            "Every series, or the one asked for, with its chapters and where each stands: its \
             step, pages, text blocks (lines), how many are reviewed, the lines Send sends \
             (send_lines) and how many of those are done (done_lines).",
        ),
        definition::<ReadGlossary>(
            "read_glossary",
            Kind::Read,
            "A series' characters and terms, each with its ID, Japanese, the English Send uses \
             and its note, and the series' summary, synopsis, notes, style and fonts. Entries of \
             the open chapter's series also give how many of its lines they come up in.",
        ),
        definition::<SetGlossary>(
            "set_glossary",
            Kind::Series,
            "Add characters and terms to a series and change the ones there, many in one call, \
             saved at once with a backup. An ID the series has changes that entry, in the fields \
             given only: one left out stays, an empty text clears it, a japanese list replaces \
             the whole list. A new ID adds an entry and needs its japanese. Change an English or \
             note already there only when the user asked or agreed. Can't delete or rename. A bad \
             entry is refused and the rest is saved, so send only the refused ones again. Answers \
             with the IDs added, each field changed with what it was before, and what was \
             refused.",
        ),
        definition::<SetSeriesText>(
            "set_series_text",
            Kind::Series,
            "Set a series' summary, synopsis, notes or style, saved at once with a backup. A text \
             left out stays as it is; an empty one clears it.",
        ),
        definition::<SendWarnings>(
            "read_send_warnings",
            Kind::Read,
            "What the Send panel warns about for a chapter, the open one or another: empty \
             (lines OCR read nothing for, which Send skips), names_without_english (entries that \
             come up with no English, so Send would guess), names_not_in_glossary (words that \
             look like a name but match no entry), unreviewed, flagged (counts by check) and \
             whos_who_off (lines whose speaker tags won't be sent).",
        ),
        definition::<OpenChapter>(
            "open_chapter",
            Kind::Opens,
            "Open a chapter in Koharu's window, in place of the one the user has open. Answers \
             with its pages: ID, label and size.",
        ),
        definition::<ReadChapter>(
            "read_chapter",
            Kind::Read,
            "A chapter's text blocks in reading order, the open chapter's or another's without \
             opening it. A block gives its number on the page, ID, Japanese, English, tags, flags \
             (Koharu's doubts) and flagged (flags raised for the user). The usual is left out: a \
             block with no type is dialogue, Japanese with no japanese_by is OCR's, and English \
             with no english_by is Send's. Read a long chapter some pages at a time.",
        ),
        definition::<FindText>(
            "find_text",
            Kind::Read,
            "Search a series' chapters for a word or phrase in the Japanese or the English, \
             without opening any. Lists at most 200 matching lines in chapter order; 'total' \
             counts them all.",
        ),
        definition::<ViewPage>(
            "view_page",
            Kind::Read,
            "Look at a page, as Koharu letters it or its original art, 1024 px on the longer \
             side. region shows only a part, enlarged: use it for small text or line breaks.",
        ),
        definition::<ViewBlock>(
            "view_block",
            Kind::Read,
            "A block's box cut from the original art at full size: what OCR read. Use it to check \
             a block's Japanese.",
        ),
        definition::<ChapterHistory>(
            "chapter_history",
            Kind::Read,
            "The open chapter's history, newest first: who made each change (user, koharu for a \
             stage the user ran, agent), why, the revisions it goes from and to, and each block's \
             fields before and after, by page and block number. 'head' is the revision now.",
        ),
        definition::<ChangesSince>(
            "changes_since",
            Kind::Read,
            "Each block's net change from a revision to now, with who wrote each text, to see \
             what the user changed since your last visit. 'head' is the revision to remember for \
             the next one.",
        ),
    ]
}

fn definition<T: JsonSchema>(name: &'static str, kind: Kind, description: &str) -> Definition {
    Definition {
        name,
        group: Group::Chapters,
        kind,
        description: description.to_owned(),
        schema: serde_json::to_value(schema_for!(T)).expect("schema serializes"),
    }
}

#[derive(Deserialize, JsonSchema)]
struct ListSeries {
    /// Only this series: its ID or part of its title.
    series: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ReadGlossary {
    /// The series' ID, from list_series; left out for the open chapter's series.
    series: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetGlossary {
    /// The series' ID, from list_series.
    series: String,
    #[serde(default)]
    characters: Vec<SetCharacter>,
    #[serde(default)]
    terms: Vec<SetTerm>,
}

// An unknown field is refused, not dropped, so a misspelt one can't look saved.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetCharacter {
    /// Short, lowercase, from the English, such as tomo; speaker tags hold it.
    id: String,
    /// Every way the lines write the name, one per item.
    japanese: Option<Vec<String>>,
    /// The name in kana.
    reading: Option<String>,
    gender: Option<GenderArgument>,
    /// The one spelling Send uses.
    english: Option<String>,
    /// What a translator needs: who they are, how they talk, what others call them.
    note: Option<String>,
    /// Send with every chapter, even where the name doesn't come up.
    always_send: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetTerm {
    /// Short, lowercase, from the English, such as magic-tower.
    id: String,
    /// Every way the lines write it, one per item.
    japanese: Option<Vec<String>>,
    /// For sorting in the window; Send never gets it.
    category: Option<CategoryArgument>,
    /// The one translation Send uses.
    english: Option<String>,
    note: Option<String>,
    /// Send with every chapter, even where it doesn't come up.
    always_send: Option<bool>,
}

/// `Gender`, as the schema shows it.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum GenderArgument {
    Male,
    Female,
    Nonbinary,
    Unknown,
}

impl From<GenderArgument> for Gender {
    fn from(gender: GenderArgument) -> Self {
        match gender {
            GenderArgument::Male => Self::Male,
            GenderArgument::Female => Self::Female,
            GenderArgument::Nonbinary => Self::Nonbinary,
            GenderArgument::Unknown => Self::Unknown,
        }
    }
}

/// `Category`, as the schema shows it.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum CategoryArgument {
    SkillOrSpell,
    Place,
    Item,
    TitleOrRank,
    Organization,
    Other,
}

impl From<CategoryArgument> for Category {
    fn from(category: CategoryArgument) -> Self {
        match category {
            CategoryArgument::SkillOrSpell => Self::SkillOrSpell,
            CategoryArgument::Place => Self::Place,
            CategoryArgument::Item => Self::Item,
            CategoryArgument::TitleOrRank => Self::TitleOrRank,
            CategoryArgument::Organization => Self::Organization,
            CategoryArgument::Other => Self::Other,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct SetSeriesText {
    /// The series' ID, from list_series.
    series: String,
    /// Two or three sentences of who and where, nothing past the chapters to be sent.
    summary: Option<String>,
    /// The window's Personal notes: the user's own, never sent.
    synopsis: Option<String>,
    /// The window's Translation notes: only what holds for every chapter, such as the official
    /// English, names to keep and a word's set translation.
    notes: Option<String>,
    /// One rule a line: honorifics, names, swearing, spelling, ellipses, SFX, speech.
    style: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct OpenChapter {
    /// The series' ID, from list_series.
    series: String,
    /// The chapter's ID, from list_series.
    chapter: String,
}

#[derive(Deserialize, JsonSchema)]
struct ReadChapter {
    /// The series' ID, from list_series; left out for the open chapter's series.
    series: Option<String>,
    /// The chapter's ID, from list_series; left out for the open chapter.
    chapter: Option<String>,
    /// Page IDs, labels or numbers, such as 1; empty or left out for every page.
    #[serde(default)]
    pages: Vec<String>,
    /// Give each block's box too.
    #[serde(default)]
    boxes: bool,
}

#[derive(Deserialize, JsonSchema)]
struct SendWarnings {
    /// The series' ID, from list_series; left out for the open chapter's series.
    series: Option<String>,
    /// The chapter's ID, from list_series; left out for the open chapter.
    chapter: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct FindText {
    /// The series' ID, from list_series; left out for the open chapter's series.
    series: Option<String>,
    /// The word or phrase to find, in Japanese or English.
    text: String,
}

/// The most matches `find_text` lists, so one call stays one tool result.
const MOST_MATCHES: usize = 200;

#[derive(Clone, Copy, Default, Deserialize, Eq, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Art {
    #[default]
    Lettered,
    Original,
}

#[derive(Deserialize, JsonSchema)]
struct ViewPage {
    page: String,
    #[serde(default)]
    art: Art,
    /// Draw each block's box with its number.
    #[serde(default)]
    boxes: bool,
    /// Only this part of the page, enlarged; the whole page when left out.
    region: Option<Region>,
}

/// A part of a page, in page pixels, as read_chapter's box is.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
struct Region {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize, JsonSchema)]
struct ViewBlock {
    /// The block's ID (its element ID).
    element: String,
}

#[derive(Deserialize, JsonSchema)]
struct ChapterHistory {
    /// Only entries after this revision.
    since: Option<u64>,
    /// The most entries to give, newest first.
    #[serde(default = "history_limit")]
    limit: usize,
    /// Only the user's entries (the koharu ones they ran included), or only agents'.
    actor: Option<HistoryActor>,
}

fn history_limit() -> usize {
    30
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum HistoryActor {
    User,
    Agent,
}

#[derive(Deserialize, JsonSchema)]
struct ChangesSince {
    /// The revision to compare with, such as the 'head' your last visit saw.
    revision: u64,
}

pub(super) async fn call(
    handle: &AppHandle<CefRuntime>,
    name: &str,
    arguments: JsonObject,
    cause: &Cause,
) -> Result<Outcome> {
    let invocation = match name {
        "list_fonts" | "set_series_fonts" | "apply_series_fonts" => {
            fonts::call(handle, name, arguments, cause).await?
        }
        "list_series" => {
            let ListSeries { series } = parse(arguments)?;
            list_series(handle, series).await?
        }
        "read_glossary" => {
            let ReadGlossary { series } = parse(arguments)?;
            read_glossary(handle, series).await?
        }
        "set_glossary" => set_glossary(handle, parse(arguments)?)?,
        "set_series_text" => set_series_text(handle, parse(arguments)?)?,
        "read_send_warnings" => {
            let SendWarnings { series, chapter } = parse(arguments)?;
            Invocation::read(
                chapter::send_warnings(&handle.state::<CurrentProject>(), series, chapter).await?,
            )?
        }
        "find_text" => {
            let FindText { series, text } = parse(arguments)?;
            find_text(handle, series, &text).await?
        }
        "open_chapter" => {
            let OpenChapter { series, chapter } = parse(arguments)?;
            // The open chapter holds its project's lock, so opening it again fails: it's shown
            // again instead, which also has the window refresh it.
            let open = {
                let current = handle.state::<CurrentProject>();
                let current = current.project.lock().await;
                current
                    .as_ref()
                    .and_then(|project| chapter::chapter_of(project.session.project_id()))
            };
            if open == Some((series.clone(), chapter.clone())) {
                super::publish_project(handle).await;
            } else {
                series::open_series_chapter(series, chapter, handle.clone())
                    .await
                    .map_err(error)?;
            }
            let snapshot = snapshot(handle).await?;
            Invocation::read(
                json!({ "pages": Project::pages(&snapshot)?.into_iter().map(|page| json!({
                "id": page.id,
                "label": page.label,
                "width": page.size.width,
                "height": page.size.height,
            })).collect::<Vec<_>>() }),
            )?
        }
        "read_chapter" => {
            let ReadChapter {
                series,
                chapter,
                pages,
                boxes,
            } = parse(arguments)?;
            if series.is_none() && chapter.is_none() {
                // The open chapter, which needn't be a series': a project opened on its own reads too.
                let (snapshot, id) = {
                    let current = handle.state::<CurrentProject>();
                    let current = current.project.lock().await;
                    let project = current.as_ref().context("no chapter is open")?;
                    (project.snapshot(), project.session.project_id())
                };
                let (series, chapter) = chapter::chapter_of(id).unzip();
                Invocation::read(json!({
                    "series": series,
                    "chapter": chapter,
                    "revision": snapshot.revision(),
                    "pages": read_pages(&snapshot, pages, boxes)?,
                }))?
            } else {
                let read =
                    chapter::chapter_read(&handle.state::<CurrentProject>(), series, chapter)
                        .await?;
                Invocation::read(json!({
                    "series": read.series.series,
                    "chapter": read.chapter,
                    "revision": read.snapshot.revision(),
                    "pages": read_pages(&read.snapshot, pages, boxes)?,
                }))?
            }
        }
        "chapter_history" => {
            let ChapterHistory {
                since,
                limit,
                actor,
            } = parse(arguments)?;
            let who = actor.map(|actor| match actor {
                HistoryActor::User => history::Who::User,
                HistoryActor::Agent => history::Who::Agent,
            });
            let current = handle.state::<CurrentProject>();
            let current = current.project.lock().await;
            let project = current.as_ref().context("no chapter is open")?;
            Invocation::read(compact(serde_json::to_value(history::history(
                &project.session,
                since.map(Revision::new),
                limit.clamp(1, 200),
                who,
            )?)?))?
        }
        "changes_since" => {
            let ChangesSince { revision } = parse(arguments)?;
            let current = handle.state::<CurrentProject>();
            let current = current.project.lock().await;
            let project = current.as_ref().context("no chapter is open")?;
            Invocation::read(compact(serde_json::to_value(history::changes_since(
                &project.session,
                Revision::new(revision),
            )?)?))?
        }
        "view_page" => {
            let ViewPage {
                page,
                art,
                boxes,
                region,
            } = parse(arguments)?;
            view_page(handle, entity(&page)?, art, boxes, region).await?
        }
        "view_block" => {
            let ViewBlock { element } = parse(arguments)?;
            view_block(handle, entity(&element)?).await?
        }
        _ => bail!("Koharu has no tool {name}"),
    };
    Ok(invocation.into())
}

/// `pages` of the chapter in `snapshot`, open or not, or every page with none given.
fn read_pages(
    snapshot: &Snapshot,
    pages: Vec<String>,
    boxes: bool,
) -> Result<Vec<agent::ReadPage>> {
    let mut given = json!({ "pages": pages });
    ids::expand(&mut given, Some(snapshot))?;
    let pages = serde_json::from_value::<Vec<EntityId>>(given["pages"].take())
        .context("a page's ID isn't one read_chapter gives")?;
    let mut read = agent::read(snapshot, &pages)?;
    if !boxes {
        for line in read.iter_mut().flat_map(|page| &mut page.lines) {
            line.r#box = None;
        }
    }
    Ok(read)
}

/// A history answer without its empty fields (no reason, no undoes, a single commit), so a long
/// history stays short for the agent. A block's `before` and `after` are values, kept as they are:
/// null there means the block or field wasn't there.
fn compact(value: Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .filter_map(|(key, value)| {
                    if key == "before" || key == "after" {
                        return Some((key, value));
                    }
                    let value = compact(value);
                    let empty = match &value {
                        Value::Null | Value::Bool(false) => true,
                        Value::Array(items) => items.is_empty(),
                        Value::Object(fields) => fields.is_empty(),
                        Value::Number(number) => key == "commits" && number.as_u64() == Some(1),
                        Value::String(_) | Value::Bool(true) => false,
                    };
                    (!empty).then_some((key, value))
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(compact).collect()),
        value => value,
    }
}

/// Each line of `series`' chapters whose Japanese holds `text`, or whose English does without
/// regard to case. A chapter with no pages yet is skipped; one that doesn't read is listed apart.
async fn find_text(
    handle: &AppHandle<CefRuntime>,
    series: Option<String>,
    text: &str,
) -> Result<Invocation> {
    let mut found = Found::new(text)?;
    let project = handle.state::<CurrentProject>();
    let series = match series {
        Some(series) => series,
        None => chapter::open_snapshot(&project)
            .await
            .and_then(|(_, of)| of)
            .map(|(series, _)| series)
            .context("no chapter of a series is open: give a series")?,
    };
    let library = series::library()?;
    let loaded = library.load(&series)?;
    for entry in in_chapter_order(&loaded.chapters) {
        let path = match library.project_path(&loaded, entry) {
            Ok(path) => path,
            Err(error) => {
                found.chapter(&entry.id, Err(error));
                continue;
            }
        };
        // No pages yet: nothing to find.
        if !path.is_dir() {
            continue;
        }
        let pages = chapter::saved_or_open(&project, &series, &entry.id, &path)
            .await
            .and_then(|(snapshot, _saved)| agent::read(&snapshot, &[]));
        found.chapter(&entry.id, pages);
    }
    Invocation::read(found.answer(&series))
}

/// `chapters` as the series home lists them. series.json keeps them in the order they were
/// added, and `find_text`'s cap must keep the earliest.
fn in_chapter_order(chapters: &[cfmt::series::Chapter]) -> Vec<&cfmt::series::Chapter> {
    let mut chapters = chapters.iter().collect::<Vec<_>>();
    chapters.sort_by(|left, right| alphanumeric_sort::compare_str(&left.id, &right.id));
    chapters
}

/// The lines `find_text` finds, chapter by chapter: all counted, the first `MOST_MATCHES` listed,
/// and the chapters that didn't read listed apart.
struct Found {
    text: String,
    lowered: String,
    total: usize,
    matches: Vec<Value>,
    unreadable: Vec<Value>,
}

impl Found {
    fn new(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            bail!("give a word or phrase to find");
        }
        Ok(Self {
            text: text.to_owned(),
            lowered: text.to_lowercase(),
            total: 0,
            matches: Vec::new(),
            unreadable: Vec::new(),
        })
    }

    /// The lines of `chapter`'s pages whose Japanese holds the text, or whose English does
    /// without regard to case; a chapter that didn't read is kept with its error.
    fn chapter(&mut self, chapter: &str, pages: Result<Vec<agent::ReadPage>>) {
        let pages = match pages {
            Ok(pages) => pages,
            Err(error) => {
                self.unreadable
                    .push(json!({ "chapter": chapter, "error": format!("{error:#}") }));
                return;
            }
        };
        for page in pages {
            for line in page.lines {
                let found = line.japanese.contains(&self.text)
                    || line
                        .english
                        .as_deref()
                        .is_some_and(|english| english.to_lowercase().contains(&self.lowered));
                if !found {
                    continue;
                }
                self.total += 1;
                if self.matches.len() < MOST_MATCHES {
                    self.matches.push(json!({
                        "chapter": chapter,
                        "page_label": page.label,
                        "page": page.page,
                        "number": line.number,
                        "id": line.id,
                        "japanese": line.japanese,
                        "english": line.english,
                    }));
                }
            }
        }
    }

    fn answer(self, series: &str) -> Value {
        let mut answer = json!({ "series": series, "total": self.total, "matches": self.matches });
        if !self.unreadable.is_empty() {
            answer["unreadable"] = json!(self.unreadable);
        }
        answer
    }
}

async fn snapshot(handle: &AppHandle<CefRuntime>) -> Result<Snapshot> {
    let current = handle.state::<CurrentProject>();
    let current = current.project.lock().await;
    Ok(current.as_ref().context("no chapter is open")?.snapshot())
}

/// Whether a series is the one `wanted` names, by its ID or part of its title, in any case.
fn is_named(id: &str, title: &str, wanted: &str) -> bool {
    let wanted = wanted.trim().to_lowercase();
    id.to_lowercase() == wanted || title.to_lowercase().contains(&wanted)
}

async fn list_series(handle: &AppHandle<CefRuntime>, wanted: Option<String>) -> Result<Invocation> {
    let mut summaries = series::list_series().await.map_err(error)?;
    if let Some(wanted) = wanted {
        let ids = summaries.iter().map(|summary| summary.id.clone());
        let ids = ids.collect::<Vec<_>>().join(", ");
        summaries.retain(|summary| is_named(&summary.id, &summary.title, &wanted));
        if summaries.is_empty() {
            bail!("no series is called {wanted}: the series are {ids}");
        }
    }
    let mut listed = Vec::new();
    for summary in summaries {
        if let Some(problem) = summary.error {
            listed.push(json!({ "id": summary.id, "error": problem }));
            continue;
        }
        let overview = series::get_series(summary.id.clone(), handle.state::<CurrentProject>())
            .await
            .map_err(error)?;
        listed.push(json!({
            "id": summary.id,
            "title": summary.title,
            "chapters": overview.chapters.into_iter().map(|chapter| json!({
                "id": chapter.id,
                "title": chapter.title,
                "step": chapter.step,
                "pages": chapter.pages,
                "lines": chapter.lines,
                "reviewed": chapter.reviewed,
                "send_lines": chapter.send_lines,
                "done_lines": chapter.done_lines,
                "error": chapter.error,
            })).collect::<Vec<_>>(),
        }));
    }
    Invocation::read(json!({ "series": listed }))
}

async fn read_glossary(handle: &AppHandle<CefRuntime>, id: Option<String>) -> Result<Invocation> {
    let open = {
        let current = handle.state::<CurrentProject>();
        let current = current.project.lock().await;
        current.as_ref().and_then(|project| {
            let (series, _) = chapter::chapter_of(project.session.project_id())?;
            Some((series, project.snapshot()))
        })
    };
    let id = id
        .or_else(|| open.as_ref().map(|(series, _)| series.clone()))
        .context("no series chapter is open: give the series' ID from list_series")?;
    let glossary = series::library()?.load(&id)?;
    let blocks = match open {
        Some((series, snapshot)) if series == id => Some(cfmt::send::blocks(&snapshot)?),
        _ => None,
    };
    Invocation::read(serde_json::to_value(agent::glossary(
        &glossary,
        blocks.as_deref(),
    ))?)
}

/// Saved as the window saves the cast, with the old file backed up. A call that changes nothing
/// saves nothing.
fn set_glossary(handle: &AppHandle<CefRuntime>, given: SetGlossary) -> Result<Invocation> {
    let SetGlossary {
        series: id,
        characters,
        terms,
    } = given;
    if characters.is_empty() && terms.is_empty() {
        bail!("give at least one character or term");
    }
    let library = series::library()?;
    let applied = cast_edit::apply(
        &library.load(&id)?,
        characters
            .into_iter()
            .map(|entry| CharacterEdit {
                id: entry.id,
                japanese: entry.japanese,
                reading: entry.reading,
                gender: entry.gender.map(Into::into),
                english: entry.english,
                note: entry.note,
                always_send: entry.always_send,
            })
            .collect(),
        terms
            .into_iter()
            .map(|entry| TermEdit {
                id: entry.id,
                japanese: entry.japanese,
                category: entry.category.map(Into::into),
                english: entry.english,
                note: entry.note,
                always_send: entry.always_send,
            })
            .collect(),
    );
    if applied.changes.is_empty() {
        if !applied.refused.is_empty() {
            bail!(
                "nothing was saved: {}",
                applied
                    .refused
                    .iter()
                    .map(|refused| format!("{:?}: {}", refused.id, refused.why))
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
    } else {
        library.save(&applied.series)?;
        handle.state::<SeriesChannel>().channel.publish(id);
    }
    Invocation::changed(json!({
        "added": applied
            .changes
            .iter()
            .filter(|change| change.field.is_none())
            .map(|change| &change.id)
            .collect::<Vec<_>>(),
        "changed": applied
            .changes
            .iter()
            .filter(|change| change.field.is_some())
            .map(|change| json!({
                "id": change.id,
                "field": change.field,
                "before": change.before,
            }))
            .collect::<Vec<_>>(),
        "refused": applied.refused,
        "characters": applied.series.characters.len(),
        "terms": applied.series.terms.len(),
    }))
}

/// Through the series home's own save, `save_series_notes`'s, which backs up the old file.
fn set_series_text(handle: &AppHandle<CefRuntime>, text: SetSeriesText) -> Result<Invocation> {
    let SetSeriesText {
        series: id,
        summary,
        synopsis,
        notes,
        style,
    } = text;
    if [&summary, &synopsis, &notes, &style]
        .iter()
        .all(|text| text.is_none())
    {
        bail!("give at least one of summary, synopsis, notes and style");
    }
    let mut changed = Vec::new();
    series::library()?.update(&id, |saved| {
        for (name, field, text) in [
            ("summary", &mut saved.summary, summary),
            ("synopsis", &mut saved.synopsis, synopsis),
            ("notes", &mut saved.notes, notes),
            ("style", &mut saved.style, style),
        ] {
            let Some(text) = text else { continue };
            let text = series::clean(Some(text));
            if *field != text {
                changed.push(json!({ "field": name, "before": field }));
                *field = text;
            }
        }
        Ok(())
    })?;
    handle.state::<SeriesChannel>().channel.publish(id);
    Invocation::changed(json!({ "changed": changed }))
}

fn error(error: crate::commands::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        serde_json::to_value(&error)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default()
    )
}

/// A page's source art, decoded.
async fn source(snapshot: &Snapshot, page: EntityId) -> Result<RgbaImage> {
    Ok(second_reading::source(snapshot, page).await?.to_rgba8())
}

fn webp(image: &RgbaImage) -> String {
    let encoded = webp::Encoder::from_rgba(image.as_raw(), image.width(), image.height())
        .encode(85.0)
        .to_vec();
    format!("data:image/webp;base64,{}", STANDARD.encode(encoded))
}

async fn view_page(
    handle: &AppHandle<CefRuntime>,
    page: EntityId,
    art: Art,
    boxes: bool,
    region: Option<Region>,
) -> Result<Invocation> {
    let snapshot = snapshot(handle).await?;
    let value = snapshot.page(page)?.page()?;
    let full = match art {
        Art::Lettered => {
            let desktop = handle.state::<Desktop>();
            let renderer = desktop.renderer();
            let rasterizer = desktop.rasterizer().await?;
            output::rendered_page(&renderer, rasterizer, &snapshot, page).await?
        }
        Art::Original => source(&snapshot, page).await?,
    };
    // Upstream 6d61cb81 lets its agent's view_page show a region of the page enlarged, so a
    // model reads text too small for it on the whole page.
    let region = region.map(|area| [area.x, area.y, area.x + area.width, area.y + area.height]);
    let (mut picture, shown) = tokio_rayon::spawn(move || {
        agent::view(&full, [value.width, value.height], region, PICTURE)
    })
    .await?;
    if boxes {
        let read = agent::read(&snapshot, &[page])?;
        let numbered = read
            .iter()
            .flat_map(|page| &page.lines)
            .filter_map(|line| {
                let [x, y, width, height] = line.r#box?;
                Some((
                    line.number,
                    [x as f64, y as f64, (x + width) as f64, (y + height) as f64],
                ))
            })
            .collect::<Vec<_>>();
        agent::draw_boxes(&mut picture, shown, &numbered);
    }
    let [left, top, right, bottom] = shown;
    let scale = f64::from(picture.width()) / (right - left);
    Ok(Invocation::read(json!({
        "page": page,
        "label": value.label,
        "width": value.width,
        "height": value.height,
        "region": [left.round(), top.round(), (right - left).round(), (bottom - top).round()],
        "scale": scale,
        "art": if art == Art::Original { "original" } else { "lettered" },
    }))?
    .with_image(format!("Page {} ({page})", value.label), webp(&picture)))
}

async fn view_block(handle: &AppHandle<CefRuntime>, layer: EntityId) -> Result<Invocation> {
    let snapshot = snapshot(handle).await?;
    let chapter::BlockCrop { page, area, image } = chapter::block_crop(&snapshot, layer).await?;
    Ok(Invocation::read(json!({
        "element": layer,
        "page": page,
        "box": [area[0].round(), area[1].round(), (area[2] - area[0]).round(), (area[3] - area[1]).round()],
        "margin": agent::BLOCK_MARGIN,
    }))?
    .with_image(format!("Block {layer}"), webp(&image)))
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;
    use cfmt::agent::{ReadLine, ReadPage};
    use koharu_scene::EntityId;
    use serde_json::json;

    use super::{Found, MOST_MATCHES, SetGlossary, compact, in_chapter_order, is_named, parse};

    #[test]
    fn a_series_is_found_by_its_id_or_part_of_its_title() {
        let named = |wanted| is_named("old-tower", "The Tower of Old: A Tale", wanted);
        for wanted in ["old-tower", "Old-Tower", "tower of old", " The Tower "] {
            assert!(named(wanted), "{wanted}");
        }
        assert!(!named("old-tow"));
        assert!(!named("castle"));
    }

    #[test]
    fn a_misspelt_glossary_field_is_refused_rather_than_dropped() {
        let given = |field: &str| {
            json!({ "series": "test", "terms": [{ "id": "tower", field: "place" }] })
                .as_object()
                .unwrap()
                .clone()
        };
        assert!(parse::<SetGlossary>(given("category")).is_ok());
        assert!(parse::<SetGlossary>(given("kind")).is_err());
    }

    fn page(lines: &[(&str, Option<&str>)]) -> ReadPage {
        ReadPage {
            page: EntityId::new(),
            label: "1".to_owned(),
            width: 100.0,
            height: 100.0,
            lines: lines
                .iter()
                .enumerate()
                .map(|(index, (japanese, english))| ReadLine {
                    number: index + 1,
                    id: EntityId::new(),
                    kind: "text",
                    japanese: (*japanese).to_owned(),
                    japanese_by: None,
                    english: english.map(str::to_owned),
                    english_by: None,
                    speaker: None,
                    spoken_to: Vec::new(),
                    talked_about: Vec::new(),
                    no_translate: false,
                    reviewed: false,
                    flags: Vec::new(),
                    flagged: Vec::new(),
                    r#box: None,
                })
                .collect(),
        }
    }

    fn chapters(answer: &serde_json::Value) -> Vec<&str> {
        answer["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|found| found["chapter"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn chapters_are_searched_in_chapter_order() {
        let chapters = ["ch10", "ch2", "ch1"].map(|id| cfmt::series::Chapter {
            id: id.to_owned(),
            title: None,
            project: format!("{id}.khr"),
            site_url: None,
        });
        let ids = in_chapter_order(&chapters)
            .into_iter()
            .map(|chapter| chapter.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["ch1", "ch2", "ch10"]);
    }

    #[test]
    fn english_matches_without_case_and_japanese_as_given() {
        let mut found = Found::new(" Lady Lamia ").unwrap();
        found.chapter(
            "ch1",
            Ok(vec![page(&[
                ("ラミア様", Some("LADY LAMIA!")),
                ("ラミア様", Some("Lamia.")),
            ])]),
        );
        let answer = found.answer("series");
        assert_eq!(answer["total"], 1);
        assert_eq!(answer["matches"][0]["number"], 1);

        let mut found = Found::new("ラミア").unwrap();
        found.chapter(
            "ch1",
            Ok(vec![page(&[("ラミア様", None), ("らみあ", None)])]),
        );
        assert_eq!(found.answer("series")["total"], 1);
    }

    #[test]
    fn the_cap_keeps_the_earliest_and_counts_them_all() {
        let lines = vec![("名前", None); MOST_MATCHES - 1];
        let mut found = Found::new("名前").unwrap();
        found.chapter("ch1", Ok(vec![page(&lines)]));
        found.chapter("ch2", Ok(vec![page(&[("名前", None), ("名前", None)])]));
        let answer = found.answer("series");
        assert_eq!(answer["total"], MOST_MATCHES + 1);
        let listed = chapters(&answer);
        assert_eq!(listed.len(), MOST_MATCHES);
        assert_eq!(listed.last(), Some(&"ch2"));
    }

    #[test]
    fn an_unreadable_chapter_doesnt_stop_the_rest() {
        let mut found = Found::new("名前").unwrap();
        found.chapter("ch1", Err(anyhow!("broken")));
        found.chapter("ch2", Ok(vec![page(&[("名前", None)])]));
        let answer = found.answer("series");
        assert_eq!(chapters(&answer), ["ch2"]);
        assert_eq!(
            answer["unreadable"],
            json!([{ "chapter": "ch1", "error": "broken" }])
        );
    }

    #[test]
    fn empty_text_is_refused() {
        assert!(Found::new("  ").is_err());
    }

    #[test]
    fn compact_drops_empty_fields_but_keeps_block_values() {
        let entry = json!({
            "revision": 4,
            "commits": 1,
            "reason": null,
            "undoes": [],
            "pages": [{ "counts": {}, "blocks": [
                { "field": "reviewed", "before": false, "after": true, "by": null },
                { "field": "english", "before": null, "after": "Hi" },
            ] }],
        });
        assert_eq!(
            compact(entry),
            json!({
                "revision": 4,
                "pages": [{ "blocks": [
                    { "field": "reviewed", "before": false, "after": true },
                    { "field": "english", "before": null, "after": "Hi" },
                ] }],
            })
        );
    }
}
