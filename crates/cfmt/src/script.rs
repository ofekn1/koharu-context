//! A chapter's script: its text as a plain text file to proofread away from the app, and
//! read back by block ID into the one batch edit ([`crate::lines`]).
//!
//! ```text
//! === p03 #2 [dialogue, wim] 0193c4f2-…
//! ja: 日本語の一行目
//! ja: 二行目
//! en: The English.
//! ```
//!
//! A block's header gives its page, its place on the page, its type and speaker, and its ID, the
//! text content entity as runs and the labels export name it. Only the ID is read back: the rest
//! is for the reader. Each line of a text is its own `ja:` or `en:` line, so a text keeps its line
//! breaks. A block the file leaves out, or a text with no lines, is left as it is.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use koharu_scene::{EntityId, Snapshot};
use serde_json::Value;

use crate::{
    lines::{Field, LineEdit},
    tags,
};

const BLOCK: &str = "===";
const JAPANESE: &str = "ja:";
const ENGLISH: &str = "en:";

/// The chapter's script, every block in reading order, under a `title` comment.
pub fn write(snapshot: &Snapshot, title: &str) -> Result<String> {
    let mut out = format!(
        "# {title}\n# Edit the text after ja: and en:, one line of text each. Keep each === line: \
         it says which block the lines below it belong to.\n"
    );
    for (page, blocks) in (1..).zip(tags::chapter(snapshot)?) {
        for (number, block) in (1..).zip(blocks.blocks) {
            let mut label = block.tags.block_type.name().to_owned();
            if let Some(speaker) = &block.tags.speaker {
                label.push_str(", ");
                label.push_str(speaker);
            }
            out.push_str(&format!(
                "\n{BLOCK} p{page:02} #{number} [{label}] {}\n",
                block.content
            ));
            text(&mut out, JAPANESE, &block.source);
            text(
                &mut out,
                ENGLISH,
                block.translation.as_deref().unwrap_or_default(),
            );
        }
    }
    Ok(out)
}

fn text(out: &mut String, prefix: &str, text: &str) {
    for line in text.split('\n') {
        out.push_str(prefix);
        if !line.is_empty() {
            out.push(' ');
            out.push_str(line);
        }
        out.push('\n');
    }
}

/// The edits a script asks for, one per text it has, by the chapter's blocks now. Texts that
/// match what the block has are left for [`crate::lines::changes`] to drop.
pub fn read(snapshot: &Snapshot, script: &str) -> Result<Vec<LineEdit>> {
    let layers = tags::chapter(snapshot)?
        .into_iter()
        .flat_map(|page| page.blocks)
        .map(|block| (block.content, block.layer))
        .collect::<BTreeMap<_, _>>();
    let mut blocks: Vec<(EntityId, BTreeMap<Field, Vec<&str>>)> = Vec::new();
    // Notepad may start the file with a byte order mark.
    for (number, line) in (1..).zip(script.trim_start_matches('\u{feff}').lines()) {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix(BLOCK) {
            let id = header
                .split_whitespace()
                .last()
                .with_context(|| format!("line {number} has no block ID"))?;
            let content: EntityId = serde_json::from_value(Value::String(id.to_owned()))
                .with_context(|| format!("line {number}: {id} isn't a block ID"))?;
            let layer = *layers
                .get(&content)
                .with_context(|| format!("line {number}: this chapter has no block {id}"))?;
            blocks.push((layer, BTreeMap::new()));
            continue;
        }
        let (field, rest) = if let Some(rest) = line.strip_prefix(JAPANESE) {
            (Field::Japanese, rest)
        } else if let Some(rest) = line.strip_prefix(ENGLISH) {
            (Field::English, rest)
        } else {
            bail!("line {number} isn't a === block line, nor a ja: or en: line");
        };
        let (_, texts) = blocks
            .last_mut()
            .with_context(|| format!("line {number} comes before any === block line"))?;
        texts
            .entry(field)
            .or_default()
            .push(rest.strip_prefix(' ').unwrap_or(rest));
    }
    Ok(blocks
        .into_iter()
        .flat_map(|(layer, texts)| {
            texts.into_iter().map(move |(field, lines)| LineEdit {
                layer,
                field,
                text: lines.join("\n"),
            })
        })
        .collect())
}
