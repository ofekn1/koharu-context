//! The overflow check: a computed check (Design once) that flags a block whose
//! English doesn't fit, as the renderer reports it when it lays out a page: the text overflows its
//! box, or it's set below the renderer's readable size. The app lays out the pages; this turns
//! what it found into flags.
//!
//! It judges the lines the checks after Write read (`after_write`): on a written chapter, the
//! lines Send translates that are done and hold English. A draft's lettering isn't judged, since
//! Send replaces it.

use std::collections::{BTreeMap, BTreeSet};

use koharu_scene::EntityId;

use crate::{
    flags::{Check, Checked},
    send::{ChapterBlock, Held},
};

/// What the renderer reported for one block, in page pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Misfit {
    /// The text needs more room than its box gives, at `font_size`.
    Overflow {
        width: f32,
        height: f32,
        box_width: f32,
        box_height: f32,
        font_size: f32,
    },
    /// The text is set at `font_size`, below the renderer's readable `minimum`.
    TooSmall { font_size: f32, minimum: f32 },
}

/// Whether the chapter's lettering is judged at all: some line holds a Send run's English. Before
/// that the app lays out no page.
pub fn written(blocks: &[ChapterBlock]) -> bool {
    blocks
        .iter()
        .any(|block| block.held.as_ref().is_some_and(Held::sent))
}

fn judged(block: &ChapterBlock) -> bool {
    block.sent()
        && block
            .held
            .as_ref()
            .is_some_and(|held| held.done() && !held.text.trim().is_empty())
}

/// The check's run, for [`crate::flags::replace`]. `laid_out` holds the pages (as
/// [`ChapterBlock::page`] counts them) the app laid out, and `found` what it reported there, by
/// text layer. A judged line on a page not laid out keeps the flag it has, and a line no longer
/// judged loses it wherever it is.
pub fn check(
    blocks: &[ChapterBlock],
    laid_out: &BTreeSet<u32>,
    found: &BTreeMap<EntityId, Vec<Misfit>>,
) -> Checked {
    let written = written(blocks);
    let mut lines = BTreeSet::new();
    let mut notes = BTreeMap::new();
    for block in blocks {
        let judged = written && judged(block);
        if judged && !laid_out.contains(&block.page) {
            continue;
        }
        lines.insert(block.content);
        if let Some(misfits) = found.get(&block.layer).filter(|_| judged)
            && let Some(note) = note(misfits)
        {
            notes.insert(block.content, note);
        }
    }
    Checked {
        check: Check::Overflow,
        lines,
        notes,
    }
}

fn note(misfits: &[Misfit]) -> Option<String> {
    let parts = misfits
        .iter()
        .map(|misfit| match *misfit {
            Misfit::Overflow {
                width,
                height,
                box_width,
                box_height,
                font_size,
            } => format!(
                "The English overflows its box: at {font_size:.0} px it needs {width:.0}×{height:.0} px, \
                 and the box is {box_width:.0}×{box_height:.0}."
            ),
            Misfit::TooSmall { font_size, minimum } => format!(
                "The English is set at {font_size:.0} px, below the readable {minimum:.0} px."
            ),
        })
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join(" "))
}

#[cfg(test)]
mod tests {
    use koharu_scene::EntityId;

    use super::*;
    use crate::{
        send::STAGE1,
        tags::{BlockType, Tags},
    };

    fn dialogue() -> Tags {
        Tags::guess(Some("dev.koharu.text.dialogue"))
    }

    fn block(page: u32, english: Option<(&str, Option<&str>)>, tags: Tags) -> ChapterBlock {
        ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page,
            source: "セリフ".into(),
            held: english.map(|(text, run)| Held {
                typed: false,
                agent: false,
                text: text.into(),
                run: run.map(str::to_owned),
            }),
            tags,
        }
    }

    fn sent(page: u32, text: &str) -> ChapterBlock {
        block(page, Some((text, Some("send/20261022-110900"))), dialogue())
    }

    const OVERFLOW: Misfit = Misfit::Overflow {
        width: 300.0,
        height: 120.0,
        box_width: 200.0,
        box_height: 100.0,
        font_size: 14.0,
    };

    #[test]
    fn a_line_that_overflows_is_flagged_with_the_sizes() {
        let blocks = [sent(1, "A long line"), sent(1, "Fits")];
        let found = BTreeMap::from([(blocks[0].layer, vec![OVERFLOW])]);
        let checked = check(&blocks, &BTreeSet::from([1]), &found);
        assert_eq!(checked.check, Check::Overflow);
        assert_eq!(
            checked.lines,
            BTreeSet::from([blocks[0].content, blocks[1].content])
        );
        assert_eq!(
            checked.notes[&blocks[0].content],
            "The English overflows its box: at 14 px it needs 300×120 px, and the box is 200×100."
        );
        assert!(!checked.notes.contains_key(&blocks[1].content));
    }

    #[test]
    fn both_misfits_go_in_one_note() {
        let blocks = [sent(1, "Tiny")];
        let found = BTreeMap::from([(
            blocks[0].layer,
            vec![
                Misfit::TooSmall {
                    font_size: 8.0,
                    minimum: 12.0,
                },
                OVERFLOW,
            ],
        )]);
        let note = &check(&blocks, &BTreeSet::from([1]), &found).notes[&blocks[0].content];
        assert!(note.starts_with(
            "The English is set at 8 px, below the readable 12 px. The English overflows"
        ));
    }

    #[test]
    fn a_page_not_laid_out_keeps_its_judged_lines_flags() {
        let blocks = [sent(1, "Edited"), sent(2, "Elsewhere")];
        let checked = check(&blocks, &BTreeSet::from([1]), &BTreeMap::new());
        assert_eq!(checked.lines, BTreeSet::from([blocks[0].content]));
    }

    #[test]
    fn a_line_no_longer_judged_loses_its_flag_on_any_page() {
        let mut not_text = dialogue();
        not_text.block_type = BlockType::NotText;
        let blocks = [
            sent(1, "Written"),
            block(2, Some(("SFX", Some("send/20261022-110900"))), not_text),
        ];
        let found = BTreeMap::from([(blocks[1].layer, vec![OVERFLOW])]);
        let checked = check(&blocks, &BTreeSet::new(), &found);
        assert_eq!(checked.lines, BTreeSet::from([blocks[1].content]));
        assert!(checked.notes.is_empty());
    }

    #[test]
    fn a_draft_and_an_unwritten_chapter_are_not_judged() {
        let stage1 = format!("{STAGE1}/20261022-110900");
        let draft = block(1, Some(("Draft", None)), dialogue());
        let kept = block(1, Some(("Kept", Some(&stage1))), dialogue());
        let found = BTreeMap::from([(draft.layer, vec![OVERFLOW]), (kept.layer, vec![OVERFLOW])]);
        // No Send run has written, so nothing is judged, and every flag clears.
        let blocks = [draft, kept];
        let checked = check(&blocks, &BTreeSet::from([1]), &found);
        assert_eq!(checked.lines.len(), 2);
        assert!(checked.notes.is_empty());
        // Written, the draft beside a Send line still isn't judged.
        let blocks = [blocks[0].clone(), sent(1, "Sent")];
        let checked = check(&blocks, &BTreeSet::from([1]), &found);
        assert!(checked.notes.is_empty());
    }
}
