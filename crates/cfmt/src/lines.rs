//! The one batch edit (Design once): a list of line edits, a before/after preview, and the
//! patches that write them as their [`Author`]. Find and replace and script import build
//! their edits here and write as the user, as typing in Properties does (the window's own
//! `set_source_text` and `set_translation` in `koharu-app`'s project, whose writes [`write`]
//! mirrors for many lines), as one undo step. The MCP server's `set_lines` writes as the
//! agent, one undo step per line.
//!
//! The agent writes as its own producer, `cfmt.agent`, as Write writes as `cfmt.send`, so "typed by
//! the user" keeps meaning them. The scene lets a producer replace only its own output, so before
//! the agent writes a line it [`release`]s what another author holds, and [`restore`]s the English
//! that release took with a foreign Japanese.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use koharu_scene::{Authored, EntityId, Origin, Patch, Snapshot, SourceText, Translation};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{add_block::Author, agent, tags};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Japanese,
    English,
}

/// One line's new text. An empty English removes the line's English, as clearing it does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct LineEdit {
    /// The text layer: what the editor selects.
    pub layer: EntityId,
    pub field: Field,
    pub text: String,
}

/// An edit that changes something, as the preview lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct LineChange {
    pub edit: LineEdit,
    /// The page's place in the project, from 1.
    pub page: u32,
    /// The block's place on its page, from 1, as the reading-order numbers show it.
    pub number: u32,
    pub before: String,
}

/// Where each block is, and its Japanese and English now, by layer.
struct Line {
    page: u32,
    number: u32,
    japanese: String,
    english: Option<String>,
}

fn lines(snapshot: &Snapshot) -> Result<BTreeMap<EntityId, Line>> {
    let mut lines = BTreeMap::new();
    for (page, blocks) in (1..).zip(tags::chapter(snapshot)?) {
        for (number, block) in (1..).zip(blocks.blocks) {
            lines.insert(
                block.layer,
                Line {
                    page,
                    number,
                    japanese: block.source,
                    english: block.translation,
                },
            );
        }
    }
    Ok(lines)
}

impl Line {
    fn text(&self, field: Field) -> &str {
        match field {
            Field::Japanese => &self.japanese,
            Field::English => self.english.as_deref().unwrap_or_default(),
        }
    }
}

/// The edits that change something, in reading order, each with the text it replaces. An edit of
/// a block the chapter doesn't have, or a second edit of the same line, fails the lot.
pub fn changes(snapshot: &Snapshot, edits: &[LineEdit]) -> Result<Vec<LineChange>> {
    let lines = lines(snapshot)?;
    let mut changes = Vec::new();
    for edit in edits {
        let line = lines
            .get(&edit.layer)
            .with_context(|| format!("{} isn't a text block of this chapter", edit.layer))?;
        if changes.iter().any(|change: &LineChange| {
            (change.edit.layer, change.edit.field) == (edit.layer, edit.field)
        }) {
            bail!("{} is edited twice", edit.layer);
        }
        let before = line.text(edit.field);
        if before != edit.text {
            changes.push(LineChange {
                edit: edit.clone(),
                page: line.page,
                number: line.number,
                before: before.to_owned(),
            });
        }
    }
    changes.sort_by_key(|change| (change.page, change.number, change.edit.field));
    Ok(changes)
}

/// The edits as [`changes`] takes them, but each must change its line, and the Japanese can't be
/// emptied: what the agent's `set_lines` checks before it writes anything. Refuses the lot with
/// every edit it refused and why.
pub fn every_change(snapshot: &Snapshot, edits: &[LineEdit]) -> Result<Vec<LineChange>> {
    let lines = lines(snapshot)?;
    let mut refused = Vec::new();
    for (index, edit) in edits.iter().enumerate() {
        let why = match lines.get(&edit.layer) {
            None => Some("isn't a text block of this chapter"),
            Some(_)
                if edits[..index]
                    .iter()
                    .any(|other| (other.layer, other.field) == (edit.layer, edit.field)) =>
            {
                Some("is edited twice")
            }
            Some(line) if line.text(edit.field) == edit.text => Some("has that text already"),
            Some(_) if edit.field == Field::Japanese && edit.text.trim().is_empty() => {
                Some("would lose its Japanese, which can't be removed")
            }
            Some(_) => None,
        };
        if let Some(why) = why {
            let field = match edit.field {
                Field::Japanese => "japanese",
                Field::English => "english",
            };
            refused.push(format!("{}'s {field} {why}", edit.layer));
        }
    }
    if !refused.is_empty() {
        bail!(
            "nothing was written: {} of the {} edits refused: {}",
            refused.len(),
            edits.len(),
            refused.join("; ")
        );
    }
    changes(snapshot, edits)
}

/// The patch that applies `edits` as the user's, or None when none changes anything. Returns the
/// layers it edits too, for the line checks.
pub fn patch(snapshot: &Snapshot, edits: &[LineEdit]) -> Result<Option<(Patch, Vec<EntityId>)>> {
    let changes = changes(snapshot, edits)?;
    if changes.is_empty() {
        return Ok(None);
    }
    let patch = write(snapshot, &changes, &Author::User)?;
    let mut layers = changes
        .iter()
        .map(|change| change.edit.layer)
        .collect::<Vec<_>>();
    layers.dedup();
    Ok(Some((patch, layers)))
}

/// The patch that writes `changes` as `author`, keeping each text's language. The user's claims the
/// lines as theirs; the agent's needs what another author holds [`release`]d first.
pub fn write(snapshot: &Snapshot, changes: &[LineChange], author: &Author) -> Result<Patch> {
    let mut patch = author.edit(snapshot);
    for change in changes {
        let edit = &change.edit;
        let content = content(snapshot, edit.layer)?;
        let text = match author {
            Author::User => {
                patch.promote_entity_to_user(edit.layer)?;
                patch.promote_entity_to_user(content)?;
                Authored::user(edit.text.clone())
            }
            Author::Agent(generation) => {
                match edit.field {
                    Field::Japanese => patch.observe::<SourceText>(content)?,
                    Field::English => patch.observe::<Translation>(content)?,
                }
                Authored::generated(edit.text.clone(), generation.clone())
            }
        };
        match edit.field {
            Field::Japanese => {
                let language = snapshot
                    .component::<SourceText>(content)?
                    .and_then(|source| source.language);
                patch.set(content, &SourceText { text, language })?;
            }
            Field::English if edit.text.is_empty() => patch.remove::<Translation>(content)?,
            Field::English => {
                let language = snapshot
                    .component::<Translation>(content)?
                    .and_then(|translation| translation.language);
                patch.set(content, &Translation { text, language })?;
            }
        }
    }
    Ok(patch.finish()?)
}

/// What the agent's write of an edit must first take from another author, since the scene lets a
/// producer replace only its own output.
pub struct Release {
    /// The patch that removes it. Empty when there's nothing to take, or the agent holds it.
    pub patch: Patch,
    /// The English taken with a foreign Japanese, to put back as its own author after the write
    /// ([`restore`]): the scene refuses a block holding English without Japanese, even between
    /// two commits.
    pub english: Option<Translation>,
}

/// What another author holds of `edit`'s line and field, to remove before the agent writes it.
pub fn release(snapshot: &Snapshot, edit: &LineEdit) -> Result<Release> {
    let content = content(snapshot, edit.layer)?;
    let foreign = |origin: &Origin| match origin {
        Origin::User => true,
        Origin::Generated(owner) => owner.producer.as_str() != agent::PRODUCER,
    };
    let translation = snapshot.component::<Translation>(content)?;
    if edit.field == Field::English {
        let take = translation
            .as_ref()
            .is_some_and(|value| foreign(&value.text.origin));
        return Ok(Release {
            patch: snapshot.patch(|patch| {
                if take {
                    patch.remove::<Translation>(content)?;
                }
                Ok(())
            })?,
            english: None,
        });
    }
    let take = snapshot
        .component::<SourceText>(content)?
        .is_some_and(|value| foreign(&value.text.origin));
    let english = translation.filter(|_| take);
    Ok(Release {
        patch: snapshot.patch(|patch| {
            if take {
                if english.is_some() {
                    patch.remove::<Translation>(content)?;
                }
                patch.remove::<SourceText>(content)?;
            }
            Ok(())
        })?,
        english,
    })
}

/// The patch that puts back the English a [`Release`] took, as the author that wrote it.
pub fn restore(snapshot: &Snapshot, layer: EntityId, english: &Translation) -> Result<Patch> {
    let content = content(snapshot, layer)?;
    Ok(match &english.text.origin {
        Origin::User => snapshot.patch(|patch| patch.set(content, english))?,
        Origin::Generated(generation) => {
            let mut patch = snapshot.edit_as(generation.clone());
            patch.observe::<Translation>(content)?;
            patch.set(content, english)?;
            patch.finish()?
        }
    })
}

fn content(snapshot: &Snapshot, layer: EntityId) -> Result<EntityId> {
    Ok(snapshot
        .text_layer(layer)
        .with_context(|| format!("element {layer} is not a text block"))?
        .content()?
        .id())
}

/// What to find, in the Japanese or the English of every block.
#[derive(Clone, Debug, Deserialize, Type)]
pub struct Find {
    pub field: Field,
    pub find: String,
    pub replace: String,
    /// Ignored for the Japanese, which has no case.
    pub match_case: bool,
}

/// Find and replace: an edit for each line where `find` occurs, with every occurrence
/// replaced, in reading order. Plain text, not a pattern.
pub fn find(snapshot: &Snapshot, find: &Find) -> Result<Vec<LineEdit>> {
    if find.find.is_empty() {
        bail!("nothing to find");
    }
    let mut edits = Vec::new();
    for (layer, line) in lines(snapshot)? {
        let text = line.text(find.field);
        if let Some(replaced) = replace(text, &find.find, &find.replace, find.match_case) {
            edits.push((
                line.page,
                line.number,
                LineEdit {
                    layer,
                    field: find.field,
                    text: replaced,
                },
            ));
        }
    }
    edits.sort_by_key(|(page, number, _)| (*page, *number));
    Ok(edits.into_iter().map(|(_, _, edit)| edit).collect())
}

/// `text` with every occurrence of `find` replaced, or None when it has none.
fn replace(text: &str, find: &str, with: &str, match_case: bool) -> Option<String> {
    if match_case {
        return text.contains(find).then(|| text.replace(find, with));
    }
    // Case-folded matching that keeps the text's own byte offsets: compare char by char, so a
    // character whose lowercase is longer can't shift them.
    let needle = find.chars().collect::<Vec<_>>();
    let chars = text.char_indices().collect::<Vec<_>>();
    let same =
        |left: char, right: char| left == right || left.to_lowercase().eq(right.to_lowercase());
    let mut out = String::new();
    let mut found = false;
    let mut at = 0;
    while at < chars.len() {
        let matched = chars.len() - at >= needle.len()
            && needle
                .iter()
                .zip(&chars[at..])
                .all(|(wanted, (_, got))| same(*got, *wanted));
        if matched {
            out.push_str(with);
            at += needle.len();
            found = true;
        } else {
            out.push(chars[at].1);
            at += 1;
        }
    }
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_every_occurrence() {
        assert_eq!(replace("a-b-a", "a", "x", true).as_deref(), Some("x-b-x"));
        assert_eq!(replace("abc", "z", "x", true), None);
    }

    #[test]
    fn ignores_case_when_asked() {
        assert_eq!(
            replace("Wim and WIM", "wim", "Vim", false).as_deref(),
            Some("Vim and Vim")
        );
        assert_eq!(replace("Wim", "wim", "Vim", true), None);
        assert_eq!(replace("一ーー", "ー", "-", false).as_deref(), Some("一--"));
    }
}
