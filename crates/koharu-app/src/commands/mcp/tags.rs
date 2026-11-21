//! The Tags group: stage 2's tags, set by the agent. One call
//! tags many lines, each its own way, as one undo step, through the same tag edits as the window's
//! Properties and recorded as the agent's change.

use std::collections::BTreeSet;

use anyhow::{Context as _, Result, bail, ensure};
use cfmt::{
    series::RESERVED_IDS,
    tags::{self, BlockType, TagEdit},
};
use koharu_agent::Invocation;
use koharu_desktop::Desktop;
use koharu_scene::{Cause, EntityId, Snapshot, Step};
use rmcp::model::JsonObject;
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Deserializer};
use serde_json::json;
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{
    Definition, Group, Kind, MOST_LINES, Outcome,
    editing::{entity, parse},
    read_lines,
};
use crate::commands::{
    ChannelExt as _, canvas::CanvasChannel, chapter, project::CurrentProject, series,
};

pub(super) fn definitions() -> Vec<Definition> {
    vec![Definition {
        name: "set_tags",
        group: Group::Tags,
        kind: Kind::Change,
        description:
            "Set the tags of several lines of the open chapter at once, as one undo step: \
                      each line's type, translate (false for text already in English), speaker, \
                      spoken_to, talked_about and reviewed. A field you leave out stays as it is; \
                      spoken_to and talked_about replace the line's whole list, and a null speaker \
                      clears it. Characters are IDs from read_glossary, and a speaker can also be \
                      unknown or multiple. Mark a line reviewed only once you've checked its \
                      Japanese and its tags against the page. Answers with each line as \
                      read_chapter shows it."
                .to_owned(),
        schema: serde_json::to_value(schema_for!(SetTags)).expect("schema serializes"),
    }]
}

pub(super) async fn call(
    handle: &AppHandle<CefRuntime>,
    name: &str,
    arguments: JsonObject,
    cause: &Cause,
) -> Result<Outcome> {
    match name {
        "set_tags" => {
            let SetTags { lines } = parse(arguments)?;
            Ok(set_tags(handle, lines, cause).await?.into())
        }
        _ => bail!("Koharu has no tool {name}"),
    }
}

#[derive(Deserialize, JsonSchema)]
struct SetTags {
    lines: Vec<LineTags>,
}

/// One line's new tags. Each field left out keeps the line's.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LineTags {
    /// The block's ID.
    element: String,
    #[serde(rename = "type", default)]
    block_type: Option<BlockTypeArgument>,
    #[serde(default)]
    translate: Option<bool>,
    /// A character's ID, `unknown` or `multiple`; null clears it.
    #[serde(default, deserialize_with = "given")]
    speaker: Option<Option<String>>,
    /// Who the line is spoken to: the whole list.
    #[serde(default)]
    spoken_to: Option<Vec<String>>,
    /// Who the line talks about in the third person, dropped subjects included: the whole list.
    #[serde(default)]
    talked_about: Option<Vec<String>>,
    #[serde(default)]
    reviewed: Option<bool>,
}

/// A field that's there, null or not: `speaker: null` clears, a missing `speaker` keeps.
fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

/// `BlockType`, as the schema shows it.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BlockTypeArgument {
    Dialogue,
    Thought,
    Narration,
    Sfx,
    Background,
    Offpanel,
    NotText,
}

impl From<BlockTypeArgument> for BlockType {
    fn from(block_type: BlockTypeArgument) -> Self {
        match block_type {
            BlockTypeArgument::Dialogue => Self::Dialogue,
            BlockTypeArgument::Thought => Self::Thought,
            BlockTypeArgument::Narration => Self::Narration,
            BlockTypeArgument::Sfx => Self::Sfx,
            BlockTypeArgument::Background => Self::Background,
            BlockTypeArgument::Offpanel => Self::Offpanel,
            BlockTypeArgument::NotText => Self::NotText,
        }
    }
}

impl LineTags {
    /// The window's tag edits that give the line these tags. The lists are replaced by turning
    /// off whoever the line names and isn't listed, and on whoever is listed.
    fn edits(&self, snapshot: &Snapshot, layer: EntityId) -> Result<Vec<TagEdit>> {
        let content = snapshot
            .text_layer(layer)
            .and_then(|layer| layer.content())
            .with_context(|| format!("{layer} isn't a text block"))?
            .id();
        let (current, _) = tags::read(snapshot, content)?;
        let mut edits = Vec::new();
        edits.extend(self.block_type.map(|kind| TagEdit::BlockType(kind.into())));
        edits.extend(self.translate.map(TagEdit::Translate));
        edits.extend(self.speaker.clone().map(TagEdit::Speaker));
        let replace = |listed: &[String], given: &[String], edit: fn(String, bool) -> TagEdit| {
            listed
                .iter()
                .filter(|id| !given.contains(id))
                .map(|id| edit(id.clone(), false))
                .chain(given.iter().map(|id| edit(id.clone(), true)))
                .collect::<Vec<_>>()
        };
        if let Some(given) = &self.spoken_to {
            edits.extend(replace(&current.addressee, given, |character, on| {
                TagEdit::Addressee { character, on }
            }));
        }
        if let Some(given) = &self.talked_about {
            edits.extend(replace(&current.refers_to, given, |character, on| {
                TagEdit::RefersTo { character, on }
            }));
        }
        edits.extend(self.reviewed.map(TagEdit::Reviewed));
        Ok(edits)
    }

    fn characters(&self) -> impl Iterator<Item = &String> {
        self.speaker
            .iter()
            .flatten()
            .chain(self.spoken_to.iter().flatten())
            .chain(self.talked_about.iter().flatten())
    }
}

async fn set_tags(
    handle: &AppHandle<CefRuntime>,
    lines: Vec<LineTags>,
    cause: &Cause,
) -> Result<Invocation> {
    ensure!(!lines.is_empty(), "give the lines to tag");
    ensure!(
        lines.len() <= MOST_LINES,
        "that's {} lines: tag at most {MOST_LINES} a call",
        lines.len()
    );
    let (commit, page, info, layers) = {
        let current = handle.state::<CurrentProject>();
        let mut current = current.project.lock().await;
        let project = current.as_mut().context("no chapter is open")?;
        // The window's pickers offer only the series' characters, so the agent is held to them.
        let (series, _) = chapter::chapter_of(project.session.project_id())
            .context("the open project isn't a series' chapter")?;
        let cast = series::library()?.load(&series)?;
        let known = cast
            .characters
            .iter()
            .map(|character| character.id.as_str())
            .chain(RESERVED_IDS)
            .collect::<BTreeSet<_>>();
        if let Some(stranger) = lines
            .iter()
            .flat_map(LineTags::characters)
            .find(|id| !known.contains(id.trim()))
        {
            bail!("{stranger} isn't a character of {series}: read_glossary lists them");
        }
        let snapshot = project.snapshot();
        let mut edits = Vec::new();
        for line in &lines {
            let layer = entity(&line.element)?;
            let changes = line.edits(&snapshot, layer)?;
            ensure!(!changes.is_empty(), "{} has no tags given", line.element);
            edits.push((layer, changes));
        }
        let layers = edits.iter().map(|(layer, _)| *layer).collect::<Vec<_>>();
        let Some(patch) = tags::edit_each(&snapshot, &edits)? else {
            bail!("the lines have those tags already");
        };
        let commit = project.session.commit(patch, cause, Step::Own).await?;
        // As the window's tag edits: Translate and not_text decide which lines the checks after
        // Write judge, so the chapter is checked in the same step.
        let commit = chapter::after_edit(project, commit, &[], cause).await;
        (commit, project.active_page(), project.info(), layers)
    };
    let desktop = handle.state::<Desktop>();
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    handle
        .state::<CanvasChannel>()
        .channel
        .publish(desktop.canvas_state());
    Invocation::changed(json!({
        "revision": commit.revision,
        "project": info,
        "result": { "lines": read_lines(&commit.snapshot, &layers)? },
    }))
}
