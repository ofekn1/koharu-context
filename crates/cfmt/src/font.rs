//! A chapter's font in one step: one font for every text block on every page, as
//! one undo step, where the Inspector's font picker changes only the blocks selected on a page.
//!
//! The chapter's font is the one most of its blocks have, so a block on any other font was set to
//! it by hand (Detect sets none), and a change can leave those as they are.

use std::collections::BTreeMap;

use anyhow::Result;
use koharu_scene::{EntityId, Origin, Patch, Snapshot, Typography};
use serde::Serialize;
use specta::Type;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct ChapterFont {
    /// The font most blocks have. None when that's no font of their own (Settings' list), or when
    /// the chapter has no text blocks.
    pub font: Option<String>,
    /// The blocks on another font than `font`.
    pub others: u32,
}

struct Block {
    layer: EntityId,
    content: EntityId,
    typography: Option<Typography>,
}

impl Block {
    fn font(&self) -> Option<&str> {
        self.typography
            .as_ref()
            .and_then(|typography| typography.preferred_font.as_deref())
    }
}

fn blocks(snapshot: &Snapshot) -> Result<Vec<Block>> {
    let mut blocks = Vec::new();
    for page in snapshot.pages() {
        let Some(group) = page.text_group()? else {
            continue;
        };
        for layer in group.text_layers()? {
            blocks.push(Block {
                layer: layer.id(),
                content: layer.content()?.id(),
                typography: snapshot.component::<Typography>(layer.id())?,
            });
        }
    }
    Ok(blocks)
}

/// The most common font, the first to reach that count in reading order on a tie.
fn most_common(blocks: &[Block]) -> Option<&str> {
    let mut counts = BTreeMap::<Option<&str>, (usize, usize)>::new();
    for (index, block) in blocks.iter().enumerate() {
        counts.entry(block.font()).or_insert((0, index)).0 += 1;
    }
    counts
        .into_iter()
        .max_by(|(_, (left, left_first)), (_, (right, right_first))| {
            left.cmp(right).then(right_first.cmp(left_first))
        })
        .and_then(|(font, _)| font)
}

pub fn chapter(snapshot: &Snapshot) -> Result<ChapterFont> {
    let blocks = blocks(snapshot)?;
    let font = most_common(&blocks);
    let others = blocks.iter().filter(|block| block.font() != font).count();
    Ok(ChapterFont {
        font: font.map(str::to_owned),
        others: u32::try_from(others)?,
    })
}

/// Sets `font` on every text block, or with `keep_others` only on those on the chapter's font now.
/// None when no block changes.
pub fn set(snapshot: &Snapshot, font: &str, keep_others: bool) -> Result<Option<Patch>> {
    let blocks = blocks(snapshot)?;
    let current = most_common(&blocks);
    let changed = blocks
        .iter()
        .filter(|block| !keep_others || block.font() == current)
        .filter(|block| block.font() != Some(font))
        .collect::<Vec<_>>();
    if changed.is_empty() {
        return Ok(None);
    }
    Ok(Some(snapshot.patch(|edit| {
        for block in &changed {
            // As the Inspector's `set_typography` does: the block becomes the user's, and a hand edit
            // stamps the typography as his. The renderer then holds a user typography's writing
            // mode, so the mode Detect inferred from the Japanese art goes back to Auto, as the
            // Inspector shows it, or English could be set vertically.
            let typography = match block.typography.clone() {
                Some(typography) => {
                    let writing_mode = if matches!(typography.origin, Origin::User) {
                        typography.writing_mode
                    } else {
                        None
                    };
                    Typography {
                        origin: Origin::User,
                        preferred_font: Some(font.to_owned()),
                        writing_mode,
                        ..typography
                    }
                }
                None => Typography {
                    origin: Origin::User,
                    preferred_font: Some(font.to_owned()),
                    font_weight: None,
                    font_style: None,
                    size: None,
                    auto_fit: true,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: None,
                    extensions: Default::default(),
                },
            };
            edit.promote_entity_to_user(block.layer)?;
            edit.promote_entity_to_user(block.content)?;
            edit.set(block.layer, &typography)?;
        }
        Ok(())
    })?))
}

#[cfg(test)]
mod tests {
    use koharu_scene::{
        At, Authored, Cause, Generation, PageDraft, ProducerId, Session, SourceText, Step,
        TextLayout, TextLayoutKind, WritingMode,
    };

    use super::*;

    /// One page per entry, each with a block per font. Returns the layers in order.
    async fn chapter_of(session: &mut Session, pages: &[&[Option<&str>]]) -> Vec<EntityId> {
        let mut layers = Vec::new();
        let patch = session
            .snapshot()
            .patch(|edit| {
                for (number, fonts) in pages.iter().enumerate() {
                    let page = edit.add_page(
                        PageDraft::new(format!("{:03}", number + 1), 800.0, 1200.0),
                        At::End,
                    )?;
                    for font in *fonts {
                        let content = edit.add_text_content(page, At::End)?;
                        edit.set(
                            content,
                            &SourceText {
                                text: Authored::user("line".to_owned()),
                                language: None,
                            },
                        )?;
                        let layer = edit.add_text_layer(
                            page,
                            At::End,
                            content,
                            &TextLayout {
                                origin: Origin::User,
                                kind: TextLayoutKind::Paragraph,
                                angle_degrees: None,
                            },
                        )?;
                        edit.set(
                            layer,
                            &Typography {
                                origin: Origin::User,
                                preferred_font: font.map(str::to_owned),
                                font_weight: Some(700),
                                font_style: None,
                                size: None,
                                auto_fit: true,
                                color: Some([1, 2, 3, 255]),
                                stroke_color: None,
                                stroke_width: None,
                                alignment: None,
                                writing_mode: Some(WritingMode::Horizontal),
                                extensions: Default::default(),
                            },
                        )?;
                        layers.push(layer);
                    }
                }
                Ok(())
            })
            .unwrap();
        session
            .commit(patch, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        layers
    }

    fn fonts(session: &Session, layers: &[EntityId]) -> Vec<Option<String>> {
        let snapshot = session.snapshot();
        layers
            .iter()
            .map(|layer| {
                snapshot
                    .component::<Typography>(*layer)
                    .unwrap()
                    .unwrap()
                    .preferred_font
            })
            .collect()
    }

    async fn apply(session: &mut Session, font: &str, keep_others: bool) {
        let patch = set(&session.snapshot(), font, keep_others)
            .unwrap()
            .unwrap();
        session
            .commit(patch, &Cause::user("Chapter font"), Step::Own)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn the_chapter_font_is_the_one_most_blocks_have() {
        let mut session = Session::memory().await.unwrap();
        chapter_of(&mut session, &[&[None, Some("Bangers")], &[None]]).await;
        assert_eq!(
            chapter(&session.snapshot()).unwrap(),
            ChapterFont {
                font: None,
                others: 1
            }
        );
    }

    #[tokio::test]
    async fn every_page_changes_and_keeps_the_rest_of_its_typography() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None, Some("Bangers")], &[None]]).await;
        apply(&mut session, "Anime Ace", false).await;
        assert_eq!(
            fonts(&session, &layers),
            vec![Some("Anime Ace".to_owned()); 3]
        );
        let typography = session
            .snapshot()
            .component::<Typography>(layers[2])
            .unwrap()
            .unwrap();
        assert_eq!(typography.font_weight, Some(700));
        assert_eq!(typography.color, Some([1, 2, 3, 255]));
        assert_eq!(typography.writing_mode, Some(WritingMode::Horizontal));
    }

    #[tokio::test]
    async fn keeping_others_leaves_a_block_set_to_another_font() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None, Some("Bangers")], &[None]]).await;
        apply(&mut session, "Anime Ace", true).await;
        assert_eq!(
            fonts(&session, &layers),
            vec![
                Some("Anime Ace".to_owned()),
                Some("Bangers".to_owned()),
                Some("Anime Ace".to_owned())
            ]
        );
        // The chapter's font is now the new one, so the next change still finds the same blocks.
        apply(&mut session, "Wild Words", true).await;
        assert_eq!(
            fonts(&session, &layers)[1..],
            [Some("Bangers".to_owned()), Some("Wild Words".to_owned())]
        );
    }

    #[tokio::test]
    async fn one_undo_puts_every_page_back() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None], &[Some("Bangers")]]).await;
        let before = fonts(&session, &layers);
        apply(&mut session, "Anime Ace", false).await;
        session.undo(&Cause::user("Undo")).await.unwrap();
        assert_eq!(fonts(&session, &layers), before);
    }

    #[tokio::test]
    async fn a_detected_writing_mode_goes_back_to_auto() {
        let mut session = Session::memory().await.unwrap();
        // The block as Detect writes it, so its typography is the pipeline's.
        let generation = Generation::new(ProducerId::new("test.detect").unwrap());
        let mut edit = session.snapshot().edit_as(generation.clone());
        let page = edit
            .add_page(PageDraft::new("001", 800.0, 1200.0), At::End)
            .unwrap();
        let content = edit.add_text_content(page, At::End).unwrap();
        let layer = edit
            .add_text_layer(
                page,
                At::End,
                content,
                &TextLayout {
                    origin: Origin::Generated(generation.clone()),
                    kind: TextLayoutKind::Paragraph,
                    angle_degrees: None,
                },
            )
            .unwrap();
        let layers = [layer];
        let patch = {
            edit.set(
                layers[0],
                &Typography {
                    origin: Origin::Generated(generation.clone()),
                    preferred_font: None,
                    font_weight: None,
                    font_style: None,
                    size: None,
                    auto_fit: true,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: Some(WritingMode::Vertical),
                    extensions: Default::default(),
                },
            )
            .unwrap();
            edit.finish().unwrap()
        };
        session
            .commit(patch, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        apply(&mut session, "Anime Ace", false).await;
        let typography = session
            .snapshot()
            .component::<Typography>(layers[0])
            .unwrap()
            .unwrap();
        assert_eq!(typography.writing_mode, None);
        assert!(matches!(typography.origin, Origin::User));
    }
}
