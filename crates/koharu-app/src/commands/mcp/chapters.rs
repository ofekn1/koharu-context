//! The Chapters group: the series, their glossaries and their chapters, opening one, and reading
//! and looking at the open chapter and its history. `inspect_project` is upstream's; `view_page` takes upstream's
//! place, with the original art as well as the lettered page, and each block's box drawn with its
//! number. The history tools only read ([`cfmt::history`]): restoring stays the user's.

use anyhow::{Context as _, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cfmt::{agent, history};
use image::RgbaImage;
use koharu_agent::{Host as _, Invocation, ToolCall};
use koharu_desktop::Desktop;
use koharu_scene::{EntityId, Revision, Snapshot};
use rmcp::model::JsonObject;
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{
    Definition, Group, Kind, Outcome,
    editing::{entity, parse},
};
use crate::commands::{
    agent::host::KoharuHost,
    chapter, output,
    project::{CurrentProject, Project},
    second_reading, series,
};

/// The longest side of a page picture, as upstream's `view_page` renders it.
const PICTURE: u32 = 1024;

pub(super) fn definitions() -> Vec<Definition> {
    vec![
        definition::<NoArguments>(
            "list_series",
            Kind::Read,
            "Every series in Koharu, with its chapters and where each stands: its step, pages, \
             text blocks (lines), how many are reviewed, the lines Send sends (send_lines) and \
             how many of those are done (done_lines): written by a Send run, the user or an agent.",
        ),
        definition::<ReadGlossary>(
            "read_glossary",
            Kind::Read,
            "A series' Characters & Terms: each character's ID (what speaker tags hold), Japanese \
             names, reading, gender, English and note, each term's Japanese, English and note, and \
             The user's series notes. The English is the one Send uses in every chapter. For the open \
             chapter's series, each entry also gives the lines it comes up in, by Send's match. \
             Read-only: the user edits the glossary themselves.",
        ),
        definition::<NoArguments>(
            "read_send_warnings",
            Kind::Read,
            "What Koharu's Send panel warns the user about for the open chapter, before a Send: \
             names_without_english (characters and terms that come up in the chapter with no \
             English chosen, so Send would guess), names_not_in_glossary (words that look like a \
             name or term but match no entry, each with the honorific it came before and the \
             lines it's on by read_chapter's page label, block number and ID), unreviewed (lines \
             the user hasn't reviewed), flagged (the flags raised for the user, counted by \
             check; read_chapter's 'flagged' has each line's), and whos_who_off (lines whose \
             speaker tags won't be sent because the switch is off). Read-only: choosing a \
             name's English, answering the name scan and reviewing stay the user's.",
        ),
        definition::<OpenChapter>(
            "open_chapter",
            Kind::Opens,
            "Open a series' chapter in Koharu's window, closing the one that's open, as the series \
             home does. The user sees it too. Answers with its pages: ID, label and size in page pixels.",
        ),
        definition::<ReadChapter>(
            "read_chapter",
            Kind::Read,
            "The open chapter's text blocks in reading order, the order Send translates them in: \
             per page its ID, label and size, and per block its number on the page, ID, type, \
             Japanese, English, who wrote each, its tags, reviewed, flags (Koharu's own doubts), \
             flagged (the flags raised for the user, such as flag_lines', each with its check and \
             note) and box in page pixels (x, y, width, height): where Detect found the \
             Japanese, not where the English is lettered. Give pages to read only those: a whole chapter \
             (50–70k characters) is often more than one tool result holds, so read a few pages \
             at a time.",
        ),
        definition::<ViewPage>(
            "view_page",
            Kind::Read,
            "Look at one page: art 'lettered' (the default) shows it as Koharu letters it, \
             'original' the raw art. boxes=true draws each block's box with its read_chapter number. \
             region (x, y, width, height in page pixels, as read_chapter's box) shows only that \
             part of the page, enlarged: use it to read small text or look at a line break up \
             close, such as a block's box with some room around it. The picture is 1024 px on \
             its longer side, the whole page shrunk to fit or a region enlarged to; the answer \
             gives the page's size in page pixels, the region shown (clipped to the page) and \
             the picture's scale, picture pixels per page pixel.",
        ),
        definition::<ViewBlock>(
            "view_block",
            Kind::Read,
            "One block's box cut from the original art at full size, with a 24 px margin: what \
             OCR read. Use it to check a block's Japanese.",
        ),
        definition::<ChapterHistory>(
            "chapter_history",
            Kind::Read,
            "The open chapter's history, newest first: who changed it (user by hand in the \
             window, koharu for a stage the user ran such as Run or a Read box's OCR, or an agent), \
             the action, the reason given, and for a run how it ended (finished, stopped, \
             failed). A run's or tool call's commits are one entry. Each entry gives the revisions \
             it goes from and to, the pages it touched, each block's field change (japanese, \
             english, type, speaker, reviewed and so on) as before and after, by read_chapter's \
             page and block numbers, and counts of everything else, such as 'blocks added' or \
             'inpaint'. An entry lists its first 12 block changes and counts the rest. 'head' is \
             the chapter's revision now.",
        ),
        definition::<ChangesSince>(
            "changes_since",
            Kind::Read,
            "Every block's net change from a revision to now, by read_chapter's page and block \
             numbers, with who wrote each text now, and how many history entries the user and agents \
             made in between. Give it the revision from your last visit to see what the user changed \
             since; 'head' is the revision to remember for the next one.",
        ),
    ]
    .into_iter()
    .chain(std::iter::once(Definition {
        name: "inspect_project",
        group: Group::Chapters,
        kind: Kind::Read,
        description: "The whole open project's state as upstream Koharu sees it, typography and \
                      configuration included. Large: prefer read_chapter."
            .to_owned(),
        schema: serde_json::to_value(schema_for!(NoArguments)).expect("schema serializes"),
    }))
    .collect()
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
struct NoArguments {}

#[derive(Deserialize, JsonSchema)]
struct ReadGlossary {
    /// The series' ID, from list_series; left out for the open chapter's series.
    series: Option<String>,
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
    /// Page IDs to read; empty or left out for every page.
    #[serde(default)]
    pages: Vec<String>,
}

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
    host: &KoharuHost,
    name: &str,
    arguments: JsonObject,
) -> Result<Outcome> {
    let invocation = match name {
        "list_series" => list_series(handle).await?,
        "read_glossary" => {
            let ReadGlossary { series } = parse(arguments)?;
            read_glossary(handle, series).await?
        }
        "read_send_warnings" => {
            Invocation::read(chapter::send_warnings(&handle.state::<CurrentProject>()).await?)?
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
            let ReadChapter { pages } = parse(arguments)?;
            let pages = pages
                .iter()
                .map(|page| entity(page))
                .collect::<Result<Vec<_>>>()?;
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
                "pages": agent::read(&snapshot, &pages)?,
            }))?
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
        _ => {
            host.invoke(
                ToolCall {
                    call_id: uuid::Uuid::new_v4().to_string(),
                    name: name.to_owned(),
                    arguments: Value::Object(arguments).to_string(),
                },
                &koharu_agent::Control::default(),
            )
            .await?
        }
    };
    Ok(invocation.into())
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

async fn snapshot(handle: &AppHandle<CefRuntime>) -> Result<Snapshot> {
    let current = handle.state::<CurrentProject>();
    let current = current.project.lock().await;
    Ok(current.as_ref().context("no chapter is open")?.snapshot())
}

async fn list_series(handle: &AppHandle<CefRuntime>) -> Result<Invocation> {
    let mut listed = Vec::new();
    for summary in series::list_series().await.map_err(error)? {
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
    use serde_json::json;

    use super::compact;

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
