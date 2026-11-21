//! Stale lines: a line whose Japanese today isn't the Japanese that the run its
//! English came from was sent with. Each line is checked against the run its English names,
//! never one run picked for the chapter, so it holds once a chapter has English from several runs.
//!
//! A computed check (Design once): its flags are [`Check::Stale`], and each run of the check
//! replaces them on the lines it covers, so a line that passes loses its flag.

use std::collections::BTreeMap;

use koharu_scene::EntityId;

use crate::{
    flags::{Check, Checked, MAX_NOTE},
    runs::{Runs, split_ref},
    send::ChapterBlock,
};

/// A line holding English made for other Japanese.
#[derive(Clone, Debug, PartialEq)]
pub struct StaleLine {
    pub layer: EntityId,
    pub content: EntityId,
    /// `<variant>/<run id>`: the run whose English the line holds.
    pub run: String,
    /// The Japanese that run was sent with.
    pub sent: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stale {
    pub lines: Vec<StaleLine>,
    /// Lines holding a run's English that can't be checked: the run records no Japanese (stage 1's,
    /// or one older than the Japanese in run files), or it no longer loads.
    pub unchecked: usize,
}

/// Each `blocks` line that holds a run's English, checked against that run. A line the user typed, or
/// one no run of ours wrote, has no run, so it's never stale. A line the run has no entry for
/// holds what Write letters for it (Translate off, or `not_text`), not the run's English.
pub fn check(blocks: &[ChapterBlock], runs: &Runs, series: &str, chapter: &str) -> Stale {
    // Each run's Japanese by block ID, loaded once; None for a run that doesn't load.
    let mut loaded = BTreeMap::<String, Option<BTreeMap<String, Option<String>>>>::new();
    let mut out = Stale::default();
    for block in blocks {
        let Some(run) = block.held.as_ref().and_then(|held| held.run.as_deref()) else {
            continue;
        };
        let sources = loaded.entry(run.to_owned()).or_insert_with(|| {
            let (variant, run_id) = split_ref(run).ok()?;
            let translation = runs.load(variant, run_id, series, chapter).ok()?;
            Some(
                translation
                    .blocks
                    .into_iter()
                    .map(|line| (line.id, line.source))
                    .collect(),
            )
        });
        let Some(sources) = sources else {
            out.unchecked += 1;
            continue;
        };
        match sources.get(&block.content.to_string()) {
            None => {}
            Some(None) => out.unchecked += 1,
            Some(Some(sent)) if *sent != block.source => out.lines.push(StaleLine {
                layer: block.layer,
                content: block.content,
                run: run.to_owned(),
                sent: sent.clone(),
            }),
            Some(Some(_)) => {}
        }
    }
    out
}

/// The flag's note: the run, and the Japanese it was sent with, cut to fit.
fn note(line: &StaleLine) -> String {
    let head = format!("{}'s English is for the Japanese it was sent: ", line.run);
    let room = MAX_NOTE.saturating_sub(head.chars().count());
    let sent = if line.sent.chars().count() > room {
        line.sent
            .chars()
            .take(room.saturating_sub(1))
            .collect::<String>()
            + "…"
    } else {
        line.sent.clone()
    };
    head + &sent
}

/// [`Check::Stale`]'s run over `blocks`, for [`crate::flags::replace`]: raised on the stale lines [`check`]
/// found, cleared from the rest.
pub fn checked(blocks: &[ChapterBlock], stale: &Stale) -> Checked {
    Checked {
        check: Check::Stale,
        lines: blocks.iter().map(|block| block.content).collect(),
        notes: stale
            .lines
            .iter()
            .map(|line| (line.content, note(line)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runs::{BlockTranslation, ChapterTranslation},
        send::Held,
        tags::Tags,
    };

    fn block(source: &str, run: Option<&str>) -> ChapterBlock {
        ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page: 1,
            source: source.into(),
            held: Some(Held {
                text: "English".into(),
                typed: run.is_none(),
                run: run.map(str::to_owned),
                agent: false,
            }),
            tags: Tags::guess(Some("dev.koharu.text.dialogue")),
        }
    }

    fn save(runs: &Runs, variant: &str, lines: &[(&ChapterBlock, Option<&str>)]) -> String {
        let run_id = runs.new_run(variant).unwrap();
        let translation = ChapterTranslation {
            variant: variant.into(),
            series: "test".into(),
            chapter: "ch01".into(),
            created_at: chrono::Utc::now(),
            blocks: lines
                .iter()
                .map(|(block, source)| {
                    BlockTranslation::new(
                        block.content.to_string(),
                        source.map(str::to_owned),
                        Some("English".into()),
                    )
                })
                .collect(),
            calls: Vec::new(),
            wall_seconds: None,
            uses_labels: Vec::new(),
            glossary: None,
        };
        runs.save(&run_id, &translation).unwrap();
        format!("{variant}/{run_id}")
    }

    #[test]
    fn each_line_is_checked_against_the_run_it_names() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        // The run each line names is filled in once the runs are saved.
        let mut blocks = vec![
            block("はい", None),
            block("いや", None),
            block("トモ！", None),
            block("えっ", None),
            // Typed by the user: no run, never stale.
            block("何", None),
            // Its run holds no entry for it: Translate off, written as it is.
            block("OK", None),
            block("あ", None),
        ];
        let send = save(
            &runs,
            "send",
            &[(&blocks[0], Some("はい")), (&blocks[1], Some("いいえ"))],
        );
        let other = save(&runs, "send@other", &[(&blocks[2], Some("トモ"))]);
        let stage1 = save(&runs, "stage1", &[(&blocks[3], None)]);
        let names = [
            Some(send.as_str()),
            Some(send.as_str()),
            Some(other.as_str()),
            Some(stage1.as_str()),
            None,
            Some(send.as_str()),
            Some("send/20200101-000000"),
        ];
        for (block, run) in blocks.iter_mut().zip(names) {
            let held = block.held.as_mut().unwrap();
            held.run = run.map(str::to_owned);
            held.typed = run.is_none();
        }
        let stale = check(&blocks, &runs, "test", "ch01");
        let found = stale
            .lines
            .iter()
            .map(|line| (line.content, line.run.as_str(), line.sent.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (blocks[1].content, send.as_str(), "いいえ"),
                (blocks[2].content, other.as_str(), "トモ")
            ]
        );
        // Stage 1's run records no Japanese, and the last run doesn't load.
        assert_eq!(stale.unchecked, 2);
    }

    #[test]
    fn a_long_sent_line_is_cut_to_fit_a_note() {
        let line = StaleLine {
            layer: EntityId::new(),
            content: EntityId::new(),
            run: "send/20261108-120000".into(),
            sent: "あ".repeat(MAX_NOTE),
        };
        let note = note(&line);
        assert_eq!(note.chars().count(), MAX_NOTE);
        assert!(note.ends_with('…'));
    }
}
