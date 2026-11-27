//! The checks after Write: free checks over a written chapter's English for the
//! mistakes a reader would see. Each is a computed check (Design once) with its own [`Check`], so
//! a fixed line loses its flag the next time they run.
//!
//! They judge a line by who wrote it (Design once): a line Send translates is done once a Send
//! run or the user wrote it, and only a done line's English is read. They run on a written chapter
//! only, one where some line holds a Send run's English. Before that every line still holds stage
//! 1's draft, and Review is checking the Japanese, not the English.
//!
//! "English the same as the Japanese" is part of [`Check::Japanese`] (the user, 2026-11-08): it's
//! only a mistake when the Japanese has kana or kanji, and then the Japanese is in the English too.
//! A line whose Japanese is punctuation or English already ("?", "OK") is the same on purpose.

use std::collections::BTreeMap;

use koharu_scene::EntityId;

use crate::{
    flags::{Check, Checked, MAX_NOTE},
    send::{ChapterBlock, Held},
    series::Series,
    tags::japanese,
};

/// The checks in the order their flags go on a line.
pub const CHECKS: [Check; 5] = [
    Check::Draft,
    Check::Empty,
    Check::Japanese,
    Check::Glossary,
    Check::Ellipsis,
];

const DOTS: &str = "...";
const ELLIPSIS: &str = "…";

/// Each check's run over `blocks`, for [`crate::flags::replace`]. On a chapter no Send run has
/// written, every check clears its flags.
pub fn check(blocks: &[ChapterBlock], series: &Series) -> Vec<Checked> {
    let mut notes = CHECKS
        .iter()
        .map(|&check| (check, BTreeMap::new()))
        .collect::<BTreeMap<Check, BTreeMap<EntityId, String>>>();
    let written = blocks
        .iter()
        .any(|block| block.held.as_ref().is_some_and(Held::sent));
    if written {
        let glossary = Glossary::new(series);
        // Done lines Send translates, with their English.
        let mut english = Vec::new();
        for block in blocks.iter().filter(|block| block.sent()) {
            let mut note = |check, note: String| {
                notes.get_mut(&check).unwrap().insert(block.content, note);
            };
            match &block.held {
                Some(held) if !held.done() => note(
                    Check::Draft,
                    "Still stage 1's draft: no Send run has English for this line.".into(),
                ),
                Some(held) if !held.text.trim().is_empty() => {
                    english.push((block, held.text.as_str()))
                }
                _ => note(
                    Check::Empty,
                    "No English, so nothing is lettered here.".into(),
                ),
            }
        }
        for &(block, text) in &english {
            let mut note = |check, note: String| {
                notes
                    .get_mut(&check)
                    .unwrap()
                    .insert(block.content, cut(note));
            };
            // English that holds Japanese is broken already, so its names aren't judged as well.
            if let Some(found) = japanese_left(&block.source, text) {
                note(Check::Japanese, found);
                continue;
            }
            let missing = glossary.missing(&block.source, text);
            if !missing.is_empty() {
                note(
                    Check::Glossary,
                    format!("Not in the English: {}", missing.join(", ")),
                );
            }
        }
        notes.insert(Check::Ellipsis, ellipses(&english));
    }
    let lines = blocks.iter().map(|block| block.content).collect::<Vec<_>>();
    CHECKS
        .iter()
        .map(|&check| Checked {
            check,
            lines: lines.iter().copied().collect(),
            notes: notes.remove(&check).unwrap_or_default(),
        })
        .collect()
}

/// A note cut to fit.
fn cut(note: String) -> String {
    if note.chars().count() <= MAX_NOTE {
        return note;
    }
    note.chars().take(MAX_NOTE - 1).collect::<String>() + ELLIPSIS
}

/// What's wrong when the English holds Japanese: the line not translated at all, or the Japanese
/// left in it. Send's contract asks again for such a line with this same rule, so a line it gave
/// up on is exactly one this check flags.
pub(crate) fn japanese_left(source: &str, english: &str) -> Option<String> {
    if english.trim() == source.trim() && source.chars().any(japanese) {
        return Some("Not translated: the English is the Japanese as it is.".into());
    }
    let mut runs = Vec::<String>::new();
    let mut last = None;
    for (index, character) in english.char_indices() {
        if !japanese(character) {
            continue;
        }
        match runs.last_mut() {
            Some(run) if last == Some(index) => run.push(character),
            _ => runs.push(character.into()),
        }
        last = Some(index + character.len_utf8());
    }
    (!runs.is_empty()).then(|| format!("Japanese left in the English: {}", runs.join(", ")))
}

/// The series' characters and terms that have an English, by their Japanese forms.
struct Glossary<'a> {
    /// Each form, longest first, with its entry's English.
    forms: Vec<(&'a str, &'a str)>,
}

impl<'a> Glossary<'a> {
    fn new(series: &'a Series) -> Self {
        let characters = series
            .characters
            .iter()
            .map(|character| (&character.names_ja, &character.english));
        let terms = series
            .terms
            .iter()
            .map(|term| (&term.source_ja, &term.english));
        let mut forms = characters
            .chain(terms)
            .filter_map(|(forms, english)| {
                let english = english
                    .as_deref()
                    .map(str::trim)
                    .filter(|e| !e.is_empty())?;
                Some(forms.iter().map(move |form| (form.as_str(), english)))
            })
            .flatten()
            .filter(|(form, _)| !form.is_empty())
            .collect::<Vec<_>>();
        forms.sort_by_key(|(form, _)| std::cmp::Reverse(form.chars().count()));
        Self { forms }
    }

    /// The entries in `source` whose English isn't in `english`, as "English (Japanese)". A form
    /// inside a longer one found in the same place is that one's, not its own: 付与術 in 付与術師
    /// is the granting caster, not granting magic.
    fn missing(&self, source: &str, english: &str) -> Vec<String> {
        let lowered = squeezed(english);
        let mut taken = Vec::<(usize, usize)>::new();
        let mut missing = Vec::<String>::new();
        for &(form, entry) in &self.forms {
            let mut found = false;
            for (start, _) in source.match_indices(form) {
                let end = start + form.len();
                if taken.iter().all(|&(from, to)| end <= from || start >= to) {
                    taken.push((start, end));
                    found = true;
                }
            }
            let listed = format!("{entry} ({form})");
            if found && !lowered.contains(&squeezed(entry)) && !missing.contains(&listed) {
                missing.push(listed);
            }
        }
        missing
    }
}

/// `text` in lower case with each run of one letter squeezed to one, so a name drawn out in a
/// shout ("Wiiiim!") is still the name.
fn squeezed(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars().flat_map(char::to_lowercase) {
        if !out.ends_with(character) {
            out.push(character);
        }
    }
    out
}

/// The lines whose ellipses aren't the chapter's: where lines use both "..." and "…", the lines
/// with the one fewer lines use, and any line with both. "…" is the odd one on a tie, as Send
/// writes "...".
fn ellipses(english: &[(&ChapterBlock, &str)]) -> BTreeMap<EntityId, String> {
    let dots = english
        .iter()
        .filter(|(_, text)| text.contains(DOTS))
        .count();
    let ellipsis = english
        .iter()
        .filter(|(_, text)| text.contains(ELLIPSIS))
        .count();
    if dots == 0 || ellipsis == 0 {
        return BTreeMap::new();
    }
    let (odd, common, others) = if dots >= ellipsis {
        (ELLIPSIS, DOTS, dots)
    } else {
        (DOTS, ELLIPSIS, ellipsis)
    };
    english
        .iter()
        .filter_map(|&(block, text)| {
            let note = if text.contains(DOTS) && text.contains(ELLIPSIS) {
                format!("Uses both {DOTS} and {ELLIPSIS}")
            } else if text.contains(odd) {
                format!("Uses {odd} where {others} other lines use {common}")
            } else {
                return None;
            };
            Some((block.content, note))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        send::Held,
        series::{Character, Gender, Term},
        tags::{BlockType, Tags},
    };

    const RUN: &str = "send/20261108-120000";

    fn block(source: &str, held: Option<(&str, Option<&str>)>) -> ChapterBlock {
        ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page: 1,
            source: source.into(),
            held: held.map(|(text, run)| Held {
                text: text.into(),
                typed: run.is_none(),
                run: run.map(str::to_owned),
                agent: false,
            }),
            tags: Tags::guess(Some("dev.koharu.text.dialogue")),
        }
    }

    fn series() -> Series {
        let mut series = Series::new("test", None);
        series.characters.push(Character {
            id: "wim".into(),
            names_ja: vec!["ヴィム".into()],
            reading: None,
            gender: Gender::Male,
            english: Some("Wim".into()),
            note: None,
            always_send: false,
        });
        for (id, form, english) in [
            ("granting-magic", "付与術", Some("granting magic")),
            ("granting-caster", "付与術師", Some("granting caster")),
            ("unnamed", "迷宮", None),
        ] {
            series.terms.push(Term {
                id: id.into(),
                source_ja: vec![form.into()],
                english: english.map(str::to_owned),
                note: None,
                always_send: false,
                category: None,
            });
        }
        series
    }

    fn found(checked: &[Checked]) -> Vec<(Check, EntityId, &str)> {
        checked
            .iter()
            .flat_map(|run| {
                run.notes
                    .iter()
                    .map(|(content, note)| (run.check, *content, note.as_str()))
            })
            .collect()
    }

    #[test]
    fn each_check_flags_what_a_reader_would_see() {
        let mut blocks = vec![
            // Drawn out in a shout, the name is still there.
            block("ヴィムくーん！", Some(("Wiiiim!", Some(RUN)))),
            // Stage 1's draft, from Koharu's translate, and from stage 1's kept run written back.
            block("はい", Some(("{\"1\": \"Yes\"", None))),
            block("いや", Some(("No", Some("stage1/20261108-110000")))),
            block("何", None),
            block("えっ", Some((" ", Some(RUN)))),
            block("ヴィムさん", Some(("ヴィムさん", Some(RUN)))),
            block("ヴィムさんが", Some(("He's ヴィム's", Some(RUN)))),
            block("付与術師だ", Some(("I'm a granting caster.", Some(RUN)))),
            block("付与術師の付与術", Some(("A caster's magic.", Some(RUN)))),
            block("ヴィム…", Some(("You...", Some(RUN)))),
            block("ねえ…", Some(("Hey...", Some(RUN)))),
            block("あの…", Some(("Um…", Some(RUN)))),
            // The same as the Japanese, on purpose.
            block("OK!!", Some(("OK!!", Some(RUN)))),
            // In the glossary with no English yet.
            block("迷宮", Some(("Dungeon", Some(RUN)))),
            // Not sent: never judged.
            block("♡", Some(("", Some(RUN)))),
            // An agent's English is done, so it's judged like a run's, not called a draft.
            block("ヴィムか", Some(("Is it you?", None))),
        ];
        let agent = blocks[15].held.as_mut().unwrap();
        (agent.typed, agent.agent) = (false, true);
        // Koharu's translate wrote it, not the user.
        blocks[1].held.as_mut().unwrap().typed = false;
        blocks[14].tags.block_type = BlockType::NotText;
        let checked = check(&blocks, &series());
        let found = found(&checked);
        let content = |index: usize| blocks[index].content;
        let draft = "Still stage 1's draft: no Send run has English for this line.";
        let mut expected = vec![
            (Check::Draft, content(1), draft),
            (Check::Draft, content(2), draft),
            (
                Check::Empty,
                content(3),
                "No English, so nothing is lettered here.",
            ),
            (
                Check::Empty,
                content(4),
                "No English, so nothing is lettered here.",
            ),
            (
                Check::Japanese,
                content(5),
                "Not translated: the English is the Japanese as it is.",
            ),
            (
                Check::Japanese,
                content(6),
                "Japanese left in the English: ヴィム",
            ),
            (
                Check::Glossary,
                content(8),
                "Not in the English: granting caster (付与術師), granting magic (付与術)",
            ),
            (
                Check::Glossary,
                content(9),
                "Not in the English: Wim (ヴィム)",
            ),
            (
                Check::Glossary,
                content(15),
                "Not in the English: Wim (ヴィム)",
            ),
            (
                Check::Ellipsis,
                content(11),
                "Uses … where 2 other lines use ...",
            ),
        ];
        expected.sort_by_key(|(check, content, _)| (*check, *content));
        let mut found = found;
        found.sort_by_key(|(check, content, _)| (*check, *content));
        assert_eq!(found, expected);
        // Each check covers every line, so a line that passes, or isn't sent any more, loses its
        // flag.
        assert!(checked.iter().all(|run| run.lines.len() == blocks.len()));
    }

    #[test]
    fn a_chapter_no_send_run_wrote_clears_every_check() {
        // Only stage 1's kept run written back and a line the user typed: nothing to judge yet.
        let blocks = [
            block("はい", Some(("Yes", None))),
            block("何", None),
            block("いや", Some(("No", Some("stage1/20261108-110000")))),
        ];
        let checked = check(&blocks, &series());
        assert_eq!(checked.len(), CHECKS.len());
        assert!(found(&checked).is_empty());
        assert!(checked.iter().all(|run| run.lines.len() == 3));
    }

    #[test]
    fn a_long_note_is_cut_to_fit() {
        let english = "あ".repeat(MAX_NOTE);
        let note = cut(japanese_left("", &english).unwrap());
        assert_eq!(note.chars().count(), MAX_NOTE);
        assert!(note.ends_with('…'));
    }
}
