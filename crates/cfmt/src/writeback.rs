//! A run's English back into Koharu, the prototype's Write to Koharu (`cfmt.writeback`) on Koharu's
//! own scene.
//!
//! In the same undo step as the English, a `not_text` block is cleared to "" (nothing lettered), and
//! a Translate-off block (English already on the page) is written as its source, so Koharu letters
//! it again: blocks Send never translates still hold stage 1's rough read, which Koharu would letter.
//!
//! Hand-edit protection: a line whose translation Koharu records as `User` is one the user typed. The
//! write leaves it alone unless he ticks it. Everything else Koharu holds (stage 1's read, or an
//! earlier run's English) is replaced. A line whose Japanese changed since the run was sent is
//! stale, and is left alone unless he ticks it too.
//!
//! A line with no Japanese is left out and listed: Koharu's scene refuses a translation on a block
//! with no source text, and one such line in the patch would fail the whole write.
//!
//! The write is its own producer, [`PRODUCER`]. The scene lets a producer replace only its own
//! output, so Koharu's Translate leaves the written lines alone, and the write releases what
//! another author holds before it writes. The generation's model names the run, which is how the
//! Chapter tab knows which run's English Koharu holds.

use anyhow::{Context as _, Result};
use koharu_scene::{
    Authored, EntityId, Generation, LanguageTag, Origin, Patch, ProducerId, Snapshot, Translation,
};
use serde::Serialize;
use specta::Type;

use crate::{
    runs::ChapterTranslation,
    send::{ChapterBlock, NeedsOcr},
    tags::BlockType,
};

/// The write's producer.
pub const PRODUCER: &str = "cfmt.send";
/// Koharu's tag for English.
const ENGLISH: &str = "en-US";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum WriteKind {
    /// The run's English.
    English,
    /// Translate off: its source, so Koharu letters it again.
    AsIs,
    /// `not_text`: cleared, so nothing is lettered.
    Clear,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct WriteLine {
    pub layer: EntityId,
    pub content: EntityId,
    pub page: u32,
    pub kind: WriteKind,
    /// What's written.
    pub text: String,
    /// What Koharu holds now.
    pub held: Option<String>,
    /// The Japanese the run was sent with, where it isn't the line's Japanese today: the run's
    /// English is for other Japanese.
    pub sent: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Type)]
pub struct WritePlan {
    /// Lines Koharu holds stage 1's read for, or an earlier run's, or nothing.
    pub write: Vec<WriteLine>,
    /// Lines the user typed: kept unless they tick them.
    pub typed: Vec<WriteLine>,
    /// Lines an agent wrote over MCP: done, as typed ones are (`Held::done`), so kept unless he
    /// ticks them.
    pub agent: Vec<WriteLine>,
    /// Lines whose Japanese changed since the run was sent, whoever holds them now, this
    /// run included: kept unless they tick them, so the run's English for the old Japanese is never
    /// written silently. One that holds the run's English already has nothing to write.
    pub stale: Vec<WriteLine>,
    /// Lines the run has English for but no Japanese recorded (stage 1's, or a run older than
    /// the Japanese in run files), so they can't be checked for stale Japanese.
    #[specta(type = f64)]
    pub unchecked: usize,
    /// Lines Koharu already holds the new text for, written by this run, the user or an agent.
    #[specta(type = f64)]
    pub unchanged: usize,
    /// Text layers Send translates that the run has no English for: missing from its reply, or
    /// added or tagged since. They keep what they hold.
    pub no_translation: Vec<EntityId>,
    /// Text layers that need OCR (`ChapterBlock::needs_ocr`), but not_text ones: nothing is written
    /// to them, whatever the run holds, until OCR reads their page. One with no Japanese that holds
    /// text the user, an agent or a run wrote is counted unchanged.
    pub no_japanese: Vec<NeedsOcr>,
}

/// What writing `run`, the run `reference` (`<variant>/<run id>`) names, would do to `blocks`. Text
/// Koharu holds from anyone but this run, the user or an agent is written again, so the line becomes
/// the run's and Koharu's Translate leaves it alone.
pub fn plan(blocks: &[ChapterBlock], reference: &str, run: &ChapterTranslation) -> WritePlan {
    let english = run
        .blocks
        .iter()
        .filter_map(|block| {
            let text = block.translation.as_deref()?;
            Some((block.id.as_str(), (text, block.source.as_deref())))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut plan = WritePlan::default();
    // A run of only some lines (an ask's) lists only its own: every other line, and the lines
    // Send skips, aren't its to write or to count as missing.
    let partial = !crate::send::whole_chapter(&run.variant);
    for block in blocks {
        if partial && !english.contains_key(block.content.to_string().as_str()) {
            continue;
        }
        let held = block.held.as_ref();
        if block.no_japanese() {
            if block.tags.block_type != BlockType::NotText {
                // One holding done text has it on purpose, and keeps it.
                if block.needs_ocr() {
                    plan.no_japanese.push(NeedsOcr {
                        layer: block.layer,
                        page: block.page,
                    });
                } else {
                    plan.unchanged += 1;
                }
                continue;
            }
            // A not_text block holding nothing has nothing to clear, and Koharu can't hold even an
            // empty translation on it without source text. One that holds text has its source
            // text, empty or not, so it's cleared as usual.
            if held.is_none() {
                plan.unchanged += 1;
                continue;
            }
        }
        let held_text = held.map(|held| held.text.as_str());
        let mut sent = None;
        let (kind, text) = if block.tags.block_type == BlockType::NotText {
            (WriteKind::Clear, String::new())
        } else if !block.tags.translate {
            (WriteKind::AsIs, block.source.clone())
        } else {
            match english.get(block.content.to_string().as_str()) {
                Some((text, source)) => {
                    match source {
                        None => plan.unchecked += 1,
                        Some(source) if *source != block.source => {
                            sent = Some((*source).to_owned());
                        }
                        Some(_) => {}
                    }
                    (WriteKind::English, (*text).to_owned())
                }
                None => {
                    plan.no_translation.push(block.layer);
                    continue;
                }
            }
        };
        let same = |held: &str| match kind {
            WriteKind::Clear => held.trim().is_empty(),
            _ => held == text,
        };
        // A stale line is listed even when it holds this run's English already, so the plan says
        // the English is for other Japanese.
        if sent.is_none()
            && held.is_some_and(|held| {
                same(&held.text)
                    && (held.typed || held.agent || held.run.as_deref() == Some(reference))
            })
        {
            plan.unchanged += 1;
            continue;
        }
        let line = WriteLine {
            layer: block.layer,
            content: block.content,
            page: block.page,
            kind,
            text,
            held: held_text.map(str::to_owned),
            sent,
        };
        if line.sent.is_some() {
            plan.stale.push(line);
        } else if held.is_some_and(|held| held.typed) {
            plan.typed.push(line);
        } else if held.is_some_and(|held| held.agent) {
            plan.agent.push(line);
        } else {
            plan.write.push(line);
        }
    }
    plan
}

/// The patch that removes the translations another author holds on `lines` (stage 1's read, or a
/// line the user typed or an agent wrote, ticked), so the write can replace them: the scene lets a
/// producer replace only its own output. Committed just before [`write`]'s patch, and undone with
/// it in one step. Empty when the write holds every line already.
pub fn release(snapshot: &Snapshot, lines: &[&WriteLine]) -> Result<Patch> {
    let mut held = Vec::new();
    for line in lines {
        if snapshot
            .component::<Translation>(line.content)?
            .is_some_and(|translation| match &translation.text.origin {
                Origin::User => true,
                Origin::Generated(owner) => owner.producer.as_str() != PRODUCER,
            })
        {
            held.push(line.content);
        }
    }
    Ok(snapshot.patch(|edit| {
        for content in &held {
            edit.remove::<Translation>(*content)?;
        }
        Ok(())
    })?)
}

/// The patch that writes `lines` as [`PRODUCER`], with `run` (`<variant>/<run id>`) as the
/// generation's model.
pub fn write(snapshot: &Snapshot, lines: &[&WriteLine], run: &str) -> Result<Patch> {
    let mut generation = Generation::new(ProducerId::new(PRODUCER)?);
    generation.model = Some(run.to_owned());
    let language = LanguageTag::new(ENGLISH)?;
    let mut edit = snapshot.edit_as(generation.clone());
    for line in lines {
        edit.observe::<Translation>(line.content)?;
        edit.set(
            line.content,
            &Translation {
                text: Authored::generated(line.text.clone(), generation.clone()),
                language: Some(language.clone()),
            },
        )
        .with_context(|| format!("failed to write page {}'s line", line.page))?;
    }
    Ok(edit.finish()?)
}

#[cfg(test)]
mod tests {
    use koharu_scene::{At, Origin, PageDraft, Session, SourceText, TextLayout, TextLayoutKind};

    use super::*;
    use crate::{
        runs::BlockTranslation,
        send::{self, Held},
        tags::TagEdit,
    };

    /// One page with a block per (source, tags edit, what Koharu holds and who wrote it). An empty
    /// source is a block OCR never read: it has no source text.
    async fn chapter(
        session: &mut Session,
        blocks: &[(&str, Option<TagEdit>, Option<(&str, bool)>)],
    ) {
        let snapshot = session.snapshot();
        let mut contents = Vec::new();
        let patch = snapshot
            .patch(|edit| {
                let page = edit.add_page(PageDraft::new("001", 800.0, 1200.0), At::End)?;
                for (source, _, _) in blocks {
                    let content = edit.add_text_content(page, At::End)?;
                    if !source.is_empty() {
                        edit.set(
                            content,
                            &SourceText {
                                text: Authored::user((*source).to_owned()),
                                language: None,
                            },
                        )?;
                    }
                    edit.add_text_layer(
                        page,
                        At::End,
                        content,
                        &TextLayout {
                            origin: Origin::User,
                            kind: TextLayoutKind::Paragraph,
                            angle_degrees: None,
                        },
                    )?;
                    contents.push(content);
                }
                Ok(())
            })
            .unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        // Stage 1's read, as Koharu's translate writes it, and the lines the user typed.
        let mut stage1 =
            Generation::new(ProducerId::new("dev.koharu.pipeline.translation").unwrap());
        stage1.model = Some("hy-mt2".into());
        let mut edit = session.snapshot().edit_as(stage1.clone());
        for (content, (_, _, held)) in contents.iter().zip(blocks) {
            if let Some((text, false)) = held {
                edit.set(
                    *content,
                    &Translation {
                        text: Authored::generated((*text).to_owned(), stage1.clone()),
                        language: None,
                    },
                )
                .unwrap();
            }
        }
        session
            .commit(
                edit.finish().unwrap(),
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let typed = session
            .snapshot()
            .patch(|edit| {
                for (content, (_, _, held)) in contents.iter().zip(blocks) {
                    if let Some((text, true)) = held {
                        edit.set(
                            *content,
                            &Translation {
                                text: Authored::user((*text).to_owned()),
                                language: None,
                            },
                        )?;
                    }
                }
                Ok(())
            })
            .unwrap();
        session
            .commit(
                typed,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let layers = crate::tags::chapter(&session.snapshot()).unwrap()[0]
            .blocks
            .iter()
            .map(|block| block.layer)
            .collect::<Vec<_>>();
        for (layer, (_, tag, _)) in layers.iter().zip(blocks) {
            if let Some(tag) = tag {
                let patch = crate::tags::edit(&session.snapshot(), &[*layer], &[tag.clone()])
                    .unwrap()
                    .unwrap();
                session
                    .commit(
                        patch,
                        &koharu_scene::Cause::user("test"),
                        koharu_scene::Step::Own,
                    )
                    .await
                    .unwrap();
            }
        }
    }

    fn run(blocks: &[send::ChapterBlock], english: &[Option<&str>]) -> ChapterTranslation {
        ChapterTranslation {
            variant: send::VARIANT.into(),
            series: "test".into(),
            chapter: "ch01".into(),
            created_at: chrono::Utc::now(),
            blocks: blocks
                .iter()
                .zip(english)
                .map(|(block, text)| {
                    BlockTranslation::new(
                        block.content.to_string(),
                        Some(block.source.clone()),
                        text.map(str::to_owned),
                    )
                })
                .collect(),
            calls: Vec::new(),
            wall_seconds: None,
            uses_labels: Vec::new(),
            glossary: None,
        }
    }

    #[tokio::test]
    async fn a_write_replaces_stage_1_keeps_typed_lines_and_letters_what_send_skips() {
        let mut session = Session::memory().await.unwrap();
        chapter(
            &mut session,
            &[
                ("トモ！", None, Some(("Tomo!", false))),
                ("はい", None, Some(("Yes, sir.", true))),
                ("OK", Some(TagEdit::Translate(false)), Some(("Okay", false))),
                (
                    "♡",
                    Some(TagEdit::BlockType(BlockType::NotText)),
                    Some(("Heart", false)),
                ),
                ("……", None, Some(("...", false))),
                ("新しい", None, None),
            ],
        )
        .await;
        let blocks = send::blocks(&session.snapshot()).unwrap();
        let translation = run(
            &blocks,
            &[Some("Tomo!!"), Some("Yeah."), None, None, Some("..."), None],
        );
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        let kinds = plan
            .write
            .iter()
            .map(|line| (line.kind, line.text.as_str()))
            .collect::<Vec<_>>();
        // Stage 1 already holds "...", but it's stage 1's, so it's written again as the run's.
        assert_eq!(
            kinds,
            [
                (WriteKind::English, "Tomo!!"),
                (WriteKind::AsIs, "OK"),
                (WriteKind::Clear, ""),
                (WriteKind::English, "...")
            ]
        );
        assert_eq!(plan.typed.len(), 1);
        assert_eq!(plan.typed[0].held.as_deref(), Some("Yes, sir."));
        assert_eq!(plan.unchanged, 0);
        assert_eq!(plan.no_translation, [blocks[5].layer]);

        // Without the typed line ticked. Stage 1's lines are Koharu's translate stage's, so
        // they're released first.
        let lines = plan.write.iter().collect::<Vec<_>>();
        assert!(write(&session.snapshot(), &lines, "send/20261022-101500").is_err());
        let freed = release(&session.snapshot(), &lines).unwrap();
        session
            .commit(
                freed,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let patch = write(&session.snapshot(), &lines, "send/20261022-101500").unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let again = super::plan(
            &send::blocks(&session.snapshot()).unwrap(),
            "send/20261022-101500",
            &translation,
        );
        assert!(again.write.is_empty());
        assert_eq!(again.unchanged, 4);
        assert!(release(&session.snapshot(), &lines).unwrap().is_empty());
        let held = send::blocks(&session.snapshot())
            .unwrap()
            .into_iter()
            .map(|block| block.held)
            .collect::<Vec<_>>();
        let written = |text: &str| {
            Some(Held {
                text: text.into(),
                typed: false,
                run: Some("send/20261022-101500".into()),
                agent: false,
            })
        };
        assert_eq!(held[0], written("Tomo!!"));
        assert_eq!(
            held[1],
            Some(Held {
                text: "Yes, sir.".into(),
                typed: true,
                run: None,
                agent: false,
            })
        );
        assert_eq!(held[2], written("OK"));
        assert_eq!(held[3], written(""));
        assert_eq!(held[4], written("..."));
        assert_eq!(held[5], None);

        // Ticked: the scene won't let a producer overwrite the user's line, so it's released first.
        assert!(
            write(
                &session.snapshot(),
                &[&plan.typed[0]],
                "send/20261022-101501"
            )
            .is_err()
        );
        let freed = release(&session.snapshot(), &[&plan.typed[0]]).unwrap();
        session
            .commit(
                freed,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let patch = write(
            &session.snapshot(),
            &[&plan.typed[0]],
            "send/20261022-101501",
        )
        .unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let block = &send::blocks(&session.snapshot()).unwrap()[1];
        assert_eq!(
            block.held,
            Some(Held {
                text: "Yeah.".into(),
                typed: false,
                run: Some("send/20261022-101501".into()),
                agent: false,
            })
        );
    }

    #[tokio::test]
    async fn a_line_whose_japanese_changed_since_the_run_is_listed_apart() {
        let mut session = Session::memory().await.unwrap();
        chapter(
            &mut session,
            &[
                ("トモ！", None, Some(("Tomo!", false))),
                ("はい", None, Some(("Yes, sir.", true))),
            ],
        )
        .await;
        let mut blocks = send::blocks(&session.snapshot()).unwrap();
        let mut translation = run(&blocks, &[Some("Tomo!!"), Some("Yeah.")]);
        // OCR misread the first line, and the user fixed it after the Send.
        blocks[0].source = "トモ？".into();
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        assert!(plan.write.is_empty());
        assert_eq!(plan.stale.len(), 1);
        assert_eq!(plan.stale[0].layer, blocks[0].layer);
        assert_eq!(plan.stale[0].sent.as_deref(), Some("トモ！"));
        assert_eq!(plan.typed.len(), 1);
        assert_eq!(plan.unchecked, 0);

        // Already written from the run, it's still listed apart, not counted as holding it.
        blocks[0].held = Some(Held {
            text: "Tomo!!".into(),
            typed: false,
            run: Some("send/20261022-101500".into()),
            agent: false,
        });
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        assert_eq!((plan.stale.len(), plan.unchanged), (1, 0));
        assert_eq!(plan.stale[0].held.as_deref(), Some("Tomo!!"));

        // A run that recorded no Japanese can't be checked, so its lines are planned as before:
        // the first holds the run's English already.
        for line in &mut translation.blocks {
            line.source = None;
        }
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        assert!(plan.stale.is_empty());
        assert_eq!((plan.unchanged, plan.unchecked), (1, 2));
    }

    #[tokio::test]
    async fn a_line_an_agent_wrote_is_kept_like_a_typed_one() {
        let mut session = Session::memory().await.unwrap();
        chapter(
            &mut session,
            &[
                ("トモ！", None, Some(("Tomo!", false))),
                ("はい", None, Some(("Yes, sir.", false))),
            ],
        )
        .await;
        let mut blocks = send::blocks(&session.snapshot()).unwrap();
        for (block, text) in blocks.iter_mut().zip(["Tomo, wait!", "Yeah."]) {
            block.held = Some(Held {
                text: text.into(),
                typed: false,
                run: None,
                agent: true,
            });
        }
        let translation = run(&blocks, &[Some("Tomo!!"), Some("Yeah.")]);
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        assert!(plan.write.is_empty());
        assert!(plan.typed.is_empty());
        assert_eq!(plan.agent.len(), 1);
        assert_eq!(plan.agent[0].held.as_deref(), Some("Tomo, wait!"));
        // The second already holds the run's English, so there's nothing to list.
        assert_eq!(plan.unchanged, 1);
    }

    #[tokio::test]
    async fn a_page_ocr_never_read_is_left_out_and_the_rest_is_written() {
        let mut session = Session::memory().await.unwrap();
        chapter(
            &mut session,
            &[
                ("トモ！", None, Some(("Tomo!", false))),
                ("", None, None),
                ("", Some(TagEdit::Translate(false)), None),
                ("", Some(TagEdit::BlockType(BlockType::NotText)), None),
            ],
        )
        .await;
        let blocks = send::blocks(&session.snapshot()).unwrap();

        // Send sends only the line with Japanese.
        let sent = send::tests::chapter(&send::tests::series(), &blocks);
        assert_eq!(sent.lines.len(), 1);
        assert_eq!(sent.sent[0].layer, blocks[0].layer);

        // A run from before Send left them out has English for the empty lines too.
        let translation = run(&blocks, &[Some("Tomo!!"), Some("Huh?"), None, None]);
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        assert_eq!(plan.write.len(), 1);
        assert_eq!(plan.write[0].layer, blocks[0].layer);
        let layers = plan
            .no_japanese
            .iter()
            .map(|line| line.layer)
            .collect::<Vec<_>>();
        assert_eq!(layers, [blocks[1].layer, blocks[2].layer]);
        assert!(plan.no_japanese.iter().all(|line| line.page == 1));
        assert!(plan.no_translation.is_empty());
        assert_eq!(plan.unchanged, 1);

        let lines = plan.write.iter().collect::<Vec<_>>();
        let freed = release(&session.snapshot(), &lines).unwrap();
        session
            .commit(
                freed,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let patch = write(&session.snapshot(), &lines, "send/20261022-101500").unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let held = send::blocks(&session.snapshot())
            .unwrap()
            .into_iter()
            .map(|block| block.held.map(|held| held.text))
            .collect::<Vec<_>>();
        assert_eq!(held, [Some("Tomo!!".to_owned()), None, None, None]);

        // A box the user added and typed English into has no Japanese on purpose: kept, not listed.
        let mut blocks = blocks;
        blocks[1].held = Some(Held {
            text: "Note".into(),
            typed: true,
            run: None,
            agent: false,
        });
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        assert_eq!(
            plan.no_japanese,
            [NeedsOcr {
                layer: blocks[2].layer,
                page: 1
            }]
        );
        assert!(plan.typed.is_empty());

        // Stage 1's draft isn't done text, so the line still needs OCR, and keeps the draft.
        blocks[1].held = Some(Held {
            text: "Huh?".into(),
            typed: false,
            run: None,
            agent: false,
        });
        let plan = super::plan(&blocks, "send/20261022-101500", &translation);
        let layers = plan
            .no_japanese
            .iter()
            .map(|line| line.layer)
            .collect::<Vec<_>>();
        assert_eq!(layers, [blocks[1].layer, blocks[2].layer]);
        assert!(plan.write.iter().all(|line| line.layer != blocks[1].layer));
    }
}
