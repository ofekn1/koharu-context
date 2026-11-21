//! The Page editing group: upstream's Agent tab tools that change pages and blocks, called through
//! [`KoharuHost`], but for upstream's `set_source_text` and `set_translation`: `set_lines`
//! writes the Japanese and English of many lines in one call, as the agent (`cfmt.agent`) instead of
//! as the user, through `cfmt::lines`, the window's own batch edit. `add_block`
//! is the fork's Read tool ([`add_block::add_block`]), with no logic of its own, `set_block_box`
//! gives a block Detect found a new box the same way ([`add_block::rebox`]), and
//! `set_reading_order` orders a page's blocks by `read_chapter`'s IDs alone, where upstream's
//! `move_element` needs the text group's ID, which only `inspect_project` shows.

use anyhow::{Context as _, Result, ensure};
use cfmt::{
    add_block::{Author, Clean, PageBox},
    agent,
    lines::{self, Field, LineChange, LineEdit},
};
use koharu_agent::{Host as _, Invocation, ToolCall};
use koharu_desktop::Desktop;
use koharu_scene::{Cause, Commit, EntityId, Revision, Step};
use rmcp::model::JsonObject;
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{Definition, Group, Kind, MOST_LINES, Outcome, read_lines};
use crate::commands::{
    ChannelExt as _, add_block,
    agent::host::KoharuHost,
    canvas::CanvasChannel,
    chapter,
    project::{CurrentProject, Project},
};

/// Upstream's tools in this group, and what each does.
const TOOLS: &[(&str, Kind)] = &[
    ("rename_page", Kind::Change),
    ("move_page", Kind::Change),
    ("delete_pages", Kind::Destroys),
    ("add_text_box", Kind::Change),
    ("set_typography", Kind::Change),
    ("set_geometry", Kind::Change),
    ("set_visibility", Kind::Change),
    ("delete_elements", Kind::Destroys),
    ("move_element", Kind::Change),
];

pub(super) fn definitions(host: &KoharuHost) -> Vec<Definition> {
    let upstream = host.tools();
    TOOLS
        .iter()
        .filter_map(|(name, kind)| {
            let tool = upstream.iter().find(|tool| tool.name == *name)?;
            let description = match *name {
                // The two boxes a block has, said where an agent picks the tool.
                "set_geometry" => format!(
                    "{} This is where the English is lettered, as a resize in the window is. \
                     It is not the block's 'box' in read_chapter, view_page and \
                     find_suspect_lines: that one is where Detect found the Japanese, which OCR \
                     read and Inpaint cleaned, and set_block_box changes it.",
                    tool.description
                ),
                "move_element" => format!(
                    "{} To put a page's text blocks in reading order, use set_reading_order, \
                     which needs no parent ID.",
                    tool.description
                ),
                _ => tool.description.clone(),
            };
            Some(Definition {
                name,
                group: Group::PageEditing,
                kind: *kind,
                description,
                schema: tool.parameters.clone(),
            })
        })
        .chain(std::iter::once(Definition {
            name: "set_lines",
            group: Group::PageEditing,
            kind: Kind::Change,
            description: format!(
                "Write the Japanese or English of many lines at once, as you, the agent, not as \
                 the user: each edit gives a block's ID, the field (japanese or english), the new \
                 text, and a short reason for the chapter's history. An empty English removes the \
                 line's English; the Japanese can't be removed. Every edit is checked before \
                 anything is written, and one bad edit (an unknown ID, a line edited twice, a text \
                 that is that already) refuses the whole call, with each refused edit and why. \
                 Each line is its own undo step, with its own reason. At most {MOST_LINES} edits \
                 a call: look over a page's lines first, then write them in one call. Answers with \
                 each line as read_chapter shows it."
            ),
            schema: serde_json::to_value(schema_for!(SetLines)).expect("schema serializes"),
        }))
        .chain(std::iter::once(Definition {
            name: "add_block",
            group: Group::PageEditing,
            kind: Kind::Change,
            description:
                "Add a text block for Japanese Detect missed, as the user's Read tool does: \
                          give the page and a box around the text in page pixels (x, y, width, \
                          height from the top left, as read_chapter's boxes). OCR reads it, it \
                          takes its place in the reading order, and it's cleaned as Detect's \
                          lines are (clean: auto cleans inside a bubble only, yes cleans the box \
                          on art too, no leaves it), as one undo step. Refused on a page Detect \
                          hasn't run on, or when the box's center is on a block already there. \
                          Answers with the block's ID, the block before it in the reading order, \
                          and what OCR read."
                    .to_owned(),
            schema: serde_json::to_value(schema_for!(AddBlock)).expect("schema serializes"),
        }))
        .chain(std::iter::once(Definition {
            name: "set_block_box",
            group: Group::PageEditing,
            kind: Kind::Change,
            description: "Give a block a new box around its Japanese, when Detect's box is the \
                          wrong size or place: the 'box' read_chapter, view_page, view_block and \
                          find_suspect_lines show, which read_with reads and, outside a bubble, \
                          the English is lettered in. Give the block and the box in page pixels \
                          (x, y, width, height from the top left). What the box now covers is \
                          cleaned as add_block cleans (clean: auto, yes or no); art cleaned \
                          under the old box stays cleaned. One undo step. The Japanese is left \
                          as it was read in the old box: look with view_block or read_with, then \
                          set_lines. Refused for a block the user drew, on a page Detect \
                          hasn't run on, or when the box's center is on another block."
                .to_owned(),
            schema: serde_json::to_value(schema_for!(SetBlockBox)).expect("schema serializes"),
        }))
        .chain(std::iter::once(Definition {
            name: "set_reading_order",
            group: Group::PageEditing,
            kind: Kind::Change,
            description: "Put a page's text blocks in reading order, the order Send translates \
                          them in: give the page and every block on it (read_chapter's IDs) in \
                          the order to read them. One undo step. Answers with the page's blocks \
                          in their new order, each with its new number."
                .to_owned(),
            schema: serde_json::to_value(schema_for!(SetReadingOrder)).expect("schema serializes"),
        }))
        .collect()
}

pub(super) async fn call(
    handle: &AppHandle<CefRuntime>,
    host: &KoharuHost,
    name: &str,
    arguments: JsonObject,
    control: &koharu_agent::Control,
    cause: &Cause,
) -> Result<Outcome> {
    match name {
        "set_lines" => {
            let SetLines { edits } = parse(arguments)?;
            set_lines(handle, edits, cause).await
        }
        "add_block" => {
            let AddBlock {
                page,
                x,
                y,
                width,
                height,
                clean,
            } = parse(arguments)?;
            let added = add_block::add_block(
                handle,
                entity(&page)?,
                PageBox {
                    x,
                    y,
                    width,
                    height,
                },
                clean.into(),
                Author::Agent(agent::generation()?),
                cause,
            )
            .await?;
            Ok(Invocation::changed(json!({ "result": added }))?.into())
        }
        "set_block_box" => {
            let SetBlockBox {
                element,
                x,
                y,
                width,
                height,
                clean,
            } = parse(arguments)?;
            let reboxed = add_block::rebox(
                handle,
                entity(&element)?,
                PageBox {
                    x,
                    y,
                    width,
                    height,
                },
                clean.into(),
                cause,
            )
            .await?;
            Ok(Invocation::changed(json!({ "result": reboxed }))?.into())
        }
        "set_reading_order" => {
            let SetReadingOrder { page, elements } = parse(arguments)?;
            let order = elements
                .iter()
                .map(|element| entity(element))
                .collect::<Result<Vec<_>>>()?;
            set_reading_order(handle, entity(&page)?, &order, cause).await
        }
        _ => Ok(host
            .invoke_as(
                ToolCall {
                    call_id: uuid::Uuid::new_v4().to_string(),
                    name: name.to_owned(),
                    arguments: Value::Object(arguments).to_string(),
                },
                control,
                cause,
            )
            .await?
            .into()),
    }
}

pub(super) fn parse<T: for<'de> Deserialize<'de>>(arguments: JsonObject) -> Result<T> {
    serde_json::from_value(Value::Object(arguments)).context("invalid arguments")
}

pub(super) fn entity(value: &str) -> Result<EntityId> {
    serde_json::from_value(Value::String(value.to_owned()))
        .with_context(|| format!("invalid ID {value}"))
}

#[derive(Deserialize, JsonSchema)]
struct AddBlock {
    /// The page's ID.
    page: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(default)]
    clean: CleanArgument,
}

/// `Clean`, as the schema shows it.
#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum CleanArgument {
    #[default]
    Auto,
    Yes,
    No,
}

impl From<CleanArgument> for Clean {
    fn from(clean: CleanArgument) -> Self {
        match clean {
            CleanArgument::Auto => Self::Auto,
            CleanArgument::Yes => Self::Yes,
            CleanArgument::No => Self::No,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct SetBlockBox {
    /// The block's ID (its element ID).
    element: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(default)]
    clean: CleanArgument,
}

#[derive(Deserialize, JsonSchema)]
struct SetReadingOrder {
    /// The page's ID.
    page: String,
    /// Every text block on the page, first to last.
    elements: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SetLines {
    edits: Vec<LineEditArgument>,
}

/// One line's new Japanese or English.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LineEditArgument {
    /// The block's ID (its element ID).
    element: String,
    field: FieldArgument,
    /// The new text. An empty English removes the line's English.
    text: String,
    /// Why, in a few words, for the chapter's history. Left out, the call's reason is used.
    #[serde(default)]
    reason: Option<String>,
}

/// `Field`, as the schema shows it.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum FieldArgument {
    Japanese,
    English,
}

impl From<FieldArgument> for Field {
    fn from(field: FieldArgument) -> Self {
        match field {
            FieldArgument::Japanese => Self::Japanese,
            FieldArgument::English => Self::English,
        }
    }
}

async fn set_reading_order(
    handle: &AppHandle<CefRuntime>,
    page: EntityId,
    order: &[EntityId],
    cause: &Cause,
) -> Result<Outcome> {
    let (commit, active, info) = {
        let current = handle.state::<CurrentProject>();
        let mut current = current.project.lock().await;
        let project = current.as_mut().context("no chapter is open")?;
        let patch = agent::reading_order(&project.snapshot(), page, order)?;
        let commit = project.session.commit(patch, cause, Step::Own).await?;
        project.reconcile_page();
        (commit, project.active_page(), project.info())
    };
    let desktop = handle.state::<Desktop>();
    desktop
        .synchronize(&commit.snapshot, active, &commit)
        .await?;
    handle
        .state::<CanvasChannel>()
        .channel
        .publish(desktop.canvas_state());
    let blocks = agent::read(&commit.snapshot, &[page])?
        .into_iter()
        .flat_map(|page| page.lines)
        .map(|line| json!({ "number": line.number, "id": line.id, "japanese": line.japanese }))
        .collect::<Vec<_>>();
    Ok(Outcome {
        invocation: Invocation::changed(json!({
            "revision": commit.revision,
            "project": info,
            "result": { "page": page, "blocks": blocks },
        }))?,
        stopped: false,
    })
}

/// Writes many lines' Japanese or English as the agent: every edit is checked first, then
/// each line is written as its own undo step (the user's call), with its own reason, all in the
/// call's one run. If a line fails to write, the lines written before it are taken back, so no page
/// is left half written.
async fn set_lines(
    handle: &AppHandle<CefRuntime>,
    edits: Vec<LineEditArgument>,
    cause: &Cause,
) -> Result<Outcome> {
    ensure!(!edits.is_empty(), "give the lines to write");
    ensure!(
        edits.len() <= MOST_LINES,
        "that's {} edits: write at most {MOST_LINES} a call",
        edits.len()
    );
    let edits = edits
        .into_iter()
        .map(|edit| {
            Ok((
                LineEdit {
                    layer: entity(&edit.element)?,
                    field: edit.field.into(),
                    text: edit.text,
                },
                edit.reason,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let (commit, page, info, layers) = {
        let current = handle.state::<CurrentProject>();
        let mut current = current.project.lock().await;
        let project = current.as_mut().context("no chapter is open")?;
        let line_edits = edits
            .iter()
            .map(|(edit, _)| edit.clone())
            .collect::<Vec<_>>();
        let changes = lines::every_change(&project.snapshot(), &line_edits)?;
        let author = Author::Agent(agent::generation()?);
        let mut written = Vec::new();
        let mut last = None;
        for change in &changes {
            let reason = edits
                .iter()
                .find(|(edit, _)| {
                    (edit.layer, edit.field) == (change.edit.layer, change.edit.field)
                })
                .and_then(|(_, reason)| reason.clone())
                .or_else(|| cause.reason.clone());
            let field = match change.edit.field {
                Field::Japanese => "japanese",
                Field::English => "english",
            };
            let cause = cause.clone().with_reason(reason).with_detail(Some(
                json!({ "element": change.edit.layer, "field": field, "text": change.edit.text })
                    .to_string(),
            ));
            match write_line(project, change, &author, &cause).await {
                Ok((commit, revisions)) => {
                    written.extend(revisions);
                    last = Some(commit);
                }
                Err(error) => {
                    if !written.is_empty() {
                        project.session.revert(written, &cause).await?;
                        project.reconcile_page();
                    }
                    return Err(error.context(format!(
                        "line {} of page {} failed to write, so the lines written before it were \
                         taken back",
                        change.number, change.page
                    )));
                }
            }
        }
        let commit = last.context("no line to write")?;
        project.reconcile_page();
        let layers = changes
            .iter()
            .map(|change| change.edit.layer)
            .collect::<Vec<_>>();
        (commit, project.active_page(), project.info(), layers)
    };
    let desktop = handle.state::<Desktop>();
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    handle
        .state::<CanvasChannel>()
        .channel
        .publish(desktop.canvas_state());
    Ok(Outcome {
        invocation: Invocation::changed(json!({
            "revision": commit.revision,
            "project": info,
            "result": { "lines": read_lines(&commit.snapshot, &layers)? },
        }))?,
        stopped: false,
    })
}

/// Writes one line as the agent, as one undo step: what another author holds is taken, the agent
/// writes, and English taken with a foreign Japanese is put back as its author's, each commit but
/// the last off the undo steps until the last takes them in. The line checks follow in the same
/// step, as after a window edit. If a commit fails, the ones before it are rolled back.
/// Returns the last commit and every revision the line made.
async fn write_line(
    project: &mut Project,
    change: &LineChange,
    author: &Author,
    cause: &Cause,
) -> Result<(Commit, Vec<Revision>)> {
    let layer = change.edit.layer;
    let mut revisions = Vec::new();
    let release = lines::release(&project.snapshot(), &change.edit)?;
    if !release.patch.is_empty() {
        revisions.push(
            project
                .session
                .commit(release.patch, cause, Step::Off)
                .await?
                .revision,
        );
    }
    let written = write_steps(
        project,
        change,
        author,
        release.english.as_ref(),
        cause,
        &mut revisions,
    )
    .await;
    let commit = match written {
        Ok(commit) => commit,
        Err(error) => {
            if !revisions.is_empty() {
                project.session.rollback(revisions, cause).await?;
            }
            return Err(error);
        }
    };
    revisions.push(commit.revision);
    let commit = chapter::after_edit(project, commit, &[layer], cause).await;
    revisions.push(commit.revision);
    revisions.dedup();
    Ok((commit, revisions))
}

/// The write of [`write_line`], and the restore of what its release took.
async fn write_steps(
    project: &mut Project,
    change: &LineChange,
    author: &Author,
    taken: Option<&koharu_scene::Translation>,
    cause: &Cause,
    revisions: &mut Vec<Revision>,
) -> Result<Commit> {
    let step = if taken.is_some() {
        Step::Off
    } else {
        Step::With(revisions.clone())
    };
    let patch = lines::write(&project.snapshot(), std::slice::from_ref(change), author)?;
    let commit = project.session.commit(patch, cause, step).await?;
    let Some(taken) = taken else {
        return Ok(commit);
    };
    revisions.push(commit.revision);
    let patch = lines::restore(&project.snapshot(), change.edit.layer, taken)?;
    Ok(project
        .session
        .commit(patch, cause, Step::With(revisions.clone()))
        .await?)
}
