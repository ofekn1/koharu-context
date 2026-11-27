//! Fonts per Review tag. A series sets one per tag in `series.json` ([`TagFonts`]), and each of its
//! chapters keeps its own copy in its project ([`ChapterFonts`]), taken when the chapter is added
//! or when the user applies the series' fonts to it. So a change to the series' fonts re-letters
//! no chapter by itself.
//!
//! A block with no font of its own letters in its tag's font from the chapter's copy: the renderer
//! asks [`block_font`] for it. The fonts aren't written onto the blocks. The scene stamps any font
//! an edit writes as the user's, and Detect keeps the user's blocks when it runs again, so every
//! block Detect made would stay behind it as a duplicate. A font set on a block in the Inspector is
//! the block's own, and it keeps that font through a change of type.
//!
//! A chapter with no copy, made before its series had fonts, letters as before: a block's own
//! font, else Settings' list. There a block was set by hand when its font isn't the one most of the
//! chapter's blocks have, the rule the Chapter font control used, so a chapter that control gave
//! one font throughout counts as on older fonts, not as set by hand throughout.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use koharu_scene::{
    Component, EntityId, FontStyle, Origin, Patch, Snapshot, Typography, ValidationContext,
};
use revision::revisioned;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::tags::{self, BlockType};

const MAX_FONT: usize = 4096;

/// The tags a font is set for, in the order the Fonts tab lists them. `not_text` isn't lettered.
pub const TAGS: [BlockType; 6] = [
    BlockType::Dialogue,
    BlockType::Thought,
    BlockType::Narration,
    BlockType::Sfx,
    BlockType::Background,
    BlockType::Offpanel,
];

/// A font as a block letters in it: the family, and its weight and style when not the family's
/// regular one.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct TagFont {
    pub font: String,
    #[serde(default)]
    pub weight: Option<u16>,
    #[serde(default)]
    pub style: Option<FontStyle>,
}

impl TagFont {
    fn validate(&self) -> std::result::Result<(), &'static str> {
        if self.font.trim().is_empty() || self.font.len() > MAX_FONT || self.font.contains('\0') {
            Err("a tag's font has no valid name")
        } else if self
            .weight
            .is_some_and(|weight| !(1..=1000).contains(&weight))
        {
            Err("a tag's font weight is outside 1 to 1000")
        } else {
            Ok(())
        }
    }

    /// A block's own font: its font, weight and style when it has a font.
    #[must_use]
    pub fn of(typography: Option<&Typography>) -> Option<Self> {
        let typography = typography?;
        Some(Self {
            font: typography.preferred_font.clone()?,
            weight: typography.font_weight,
            style: typography.font_style,
        })
    }
}

/// A font per tag. A tag left empty letters in dialogue's font.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct TagFonts {
    #[serde(default)]
    pub dialogue: Option<TagFont>,
    #[serde(default)]
    pub thought: Option<TagFont>,
    #[serde(default)]
    pub narration: Option<TagFont>,
    #[serde(default)]
    pub sfx: Option<TagFont>,
    #[serde(default)]
    pub background: Option<TagFont>,
    #[serde(default)]
    pub offpanel: Option<TagFont>,
}

impl TagFonts {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        TAGS.iter().all(|tag| self.get(*tag).is_none())
    }

    /// The font set for `tag` itself.
    #[must_use]
    pub fn get(&self, tag: BlockType) -> Option<&TagFont> {
        match tag {
            BlockType::Dialogue => self.dialogue.as_ref(),
            BlockType::Thought => self.thought.as_ref(),
            BlockType::Narration => self.narration.as_ref(),
            BlockType::Sfx => self.sfx.as_ref(),
            BlockType::Background => self.background.as_ref(),
            BlockType::Offpanel => self.offpanel.as_ref(),
            BlockType::NotText => None,
        }
    }

    /// The font a block tagged `tag` letters in: its tag's, else dialogue's.
    #[must_use]
    pub fn font_for(&self, tag: BlockType) -> Option<&TagFont> {
        self.get(tag).or(self.dialogue.as_ref())
    }

    pub fn set(&mut self, tag: BlockType, font: Option<TagFont>) -> Result<()> {
        let slot = match tag {
            BlockType::Dialogue => &mut self.dialogue,
            BlockType::Thought => &mut self.thought,
            BlockType::Narration => &mut self.narration,
            BlockType::Sfx => &mut self.sfx,
            BlockType::Background => &mut self.background,
            BlockType::Offpanel => &mut self.offpanel,
            BlockType::NotText => anyhow::bail!("not_text isn't lettered, so it has no font"),
        };
        *slot = font;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        for tag in TAGS {
            if let Some(font) = self.get(tag)
                && let Err(error) = font.validate()
            {
                anyhow::bail!("{}: {error}", tag.name());
            }
        }
        Ok(())
    }
}

/// The chapter's copy of its series' fonts, on its project.
#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
pub struct ChapterFonts {
    pub fonts: TagFonts,
}

impl Component for ChapterFonts {
    const KIND: &'static str = "cfmt.fonts";

    fn validate(&self, _context: &ValidationContext<'_>) -> koharu_scene::Result<()> {
        self.fonts
            .validate()
            .map_err(|error| koharu_scene::Error::Invalid(format!("{error:#}")))
    }
}

/// The chapter's copy, None when it has none.
pub fn copy(snapshot: &Snapshot) -> Result<Option<TagFonts>> {
    Ok(snapshot
        .project_component::<ChapterFonts>()?
        .map(|chapter| chapter.fonts))
}

/// The font a block with no font of its own letters in: its tag's in the chapter's copy, as
/// Review shows its tag (the guess while it has none). None with no copy, and then Settings' list.
pub fn block_font(snapshot: &Snapshot, content: EntityId) -> Result<Option<TagFont>> {
    let Some(fonts) = copy(snapshot)? else {
        return Ok(None);
    };
    let (tags, _) = tags::read(snapshot, content)?;
    Ok(fonts.font_for(tags.block_type).cloned())
}

/// A text block's font, as the Inspector and the Apply dialog show it.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct BlockFont {
    pub layer: EntityId,
    pub page: EntityId,
    /// The page's place in the chapter, from 1.
    pub page_number: u32,
    pub block_type: BlockType,
    /// Its own font. None when it letters in its tag's font, or with no copy in Settings' list.
    pub own: Option<TagFont>,
}

/// The chapter's fonts for the Inspector with no block selected.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct ChapterFontsView {
    /// The chapter's copy, None before the series' fonts were applied to it.
    pub copy: Option<TagFonts>,
    /// Every text block in reading order.
    pub blocks: Vec<BlockFont>,
    /// The font most blocks have, None when that's no font of their own. With no copy, a block on
    /// another font was set by hand.
    pub most_common: Option<String>,
    /// The blocks set by hand: with a copy, those with a font of their own; without one, those on
    /// another font than `most_common`.
    pub hand_set: Vec<EntityId>,
}

struct Block {
    layer: EntityId,
    content: EntityId,
    page: EntityId,
    page_number: u32,
    block_type: BlockType,
    typography: Option<Typography>,
}

impl Block {
    fn font(&self) -> Option<&str> {
        self.typography
            .as_ref()
            .and_then(|typography| typography.preferred_font.as_deref())
    }

    fn own(&self) -> Option<TagFont> {
        TagFont::of(self.typography.as_ref())
    }

    /// What it letters in now: its own font, else its tag's in `copy`. None for Settings' list.
    fn lettered(&self, copy: Option<&TagFonts>) -> Option<TagFont> {
        self.own()
            .or_else(|| copy.and_then(|fonts| fonts.font_for(self.block_type).cloned()))
    }
}

fn blocks(snapshot: &Snapshot) -> Result<Vec<Block>> {
    let mut blocks = Vec::new();
    for (index, page) in snapshot.pages().enumerate() {
        let Some(group) = page.text_group()? else {
            continue;
        };
        for layer in group.text_layers()? {
            let content = layer.content()?.id();
            blocks.push(Block {
                layer: layer.id(),
                content,
                page: page.id(),
                page_number: u32::try_from(index + 1)?,
                block_type: tags::read(snapshot, content)?.0.block_type,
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

fn hand_set<'a>(blocks: &'a [Block], copy: Option<&TagFonts>) -> Vec<&'a Block> {
    match copy {
        Some(_) => blocks
            .iter()
            .filter(|block| block.font().is_some())
            .collect(),
        None => {
            let common = most_common(blocks);
            blocks
                .iter()
                .filter(|block| block.font() != common)
                .collect()
        }
    }
}

pub fn chapter(snapshot: &Snapshot) -> Result<ChapterFontsView> {
    let copy = copy(snapshot)?;
    let blocks = blocks(snapshot)?;
    Ok(ChapterFontsView {
        hand_set: hand_set(&blocks, copy.as_ref())
            .iter()
            .map(|block| block.layer)
            .collect(),
        most_common: most_common(&blocks).map(str::to_owned),
        blocks: blocks
            .iter()
            .map(|block| BlockFont {
                layer: block.layer,
                page: block.page,
                page_number: block.page_number,
                block_type: block.block_type,
                own: block.own(),
            })
            .collect(),
        copy,
    })
}

/// A tag's row in the Apply dialog.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct ApplyRow {
    pub block_type: BlockType,
    /// The font most of the tag's blocks not set by hand letter in now. None for Settings' list,
    /// or when it has no such block.
    pub now: Option<TagFont>,
    pub after: Option<TagFont>,
    /// Its blocks not set by hand.
    pub blocks: u32,
    /// Of those, the ones that letter in another font after.
    pub changes: u32,
}

/// What applying the series' fonts changes, for the dialog that asks first.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct ApplyPreview {
    pub rows: Vec<ApplyRow>,
    /// The blocks set by hand, which keep their font unless the user ticks them too.
    pub hand_set: Vec<BlockFont>,
    /// The blocks not set by hand that change.
    pub changes: u32,
}

pub fn preview(snapshot: &Snapshot, series: &TagFonts) -> Result<ApplyPreview> {
    let copy = copy(snapshot)?;
    let blocks = blocks(snapshot)?;
    let hand_set = hand_set(&blocks, copy.as_ref());
    let is_hand_set = |block: &Block| hand_set.iter().any(|set| set.layer == block.layer);
    let mut rows = Vec::new();
    let mut changes = 0;
    for tag in TAGS {
        let tagged = blocks
            .iter()
            .filter(|block| lettered_as(block.block_type) == tag && !is_hand_set(block))
            .collect::<Vec<_>>();
        let after = series.font_for(tag).cloned();
        // The most common, the first to reach that count in reading order on a tie. A font has no
        // order, so the counts are a list.
        let mut now = Vec::<(Option<TagFont>, usize)>::new();
        for block in &tagged {
            let font = block.lettered(copy.as_ref());
            match now.iter_mut().find(|(counted, _)| *counted == font) {
                Some((_, count)) => *count += 1,
                None => now.push((font, 1)),
            }
        }
        let tag_changes = tagged
            .iter()
            .filter(|block| block.lettered(copy.as_ref()) != after)
            .count();
        changes += tag_changes;
        rows.push(ApplyRow {
            block_type: tag,
            now: now
                .into_iter()
                .rev()
                .max_by_key(|(_, count)| *count)
                .and_then(|(font, _)| font),
            after,
            blocks: u32::try_from(tagged.len())?,
            changes: u32::try_from(tag_changes)?,
        });
    }
    Ok(ApplyPreview {
        rows,
        hand_set: hand_set
            .iter()
            .map(|block| BlockFont {
                layer: block.layer,
                page: block.page,
                page_number: block.page_number,
                block_type: block.block_type,
                own: block.own(),
            })
            .collect(),
        changes: u32::try_from(changes)?,
    })
}

/// The tag whose row a block counts under: `not_text` letters in dialogue's font, if at all.
fn lettered_as(block_type: BlockType) -> BlockType {
    match block_type {
        BlockType::NotText => BlockType::Dialogue,
        tag => tag,
    }
}

/// Makes `series` the chapter's copy, and puts the blocks not set by hand on their tag's font,
/// and with `hand_set` those too, as one undo step. None when nothing changes.
pub fn apply(snapshot: &Snapshot, series: &TagFonts, hand_set_too: bool) -> Result<Option<Patch>> {
    ensure!(!series.is_empty(), "the series has no fonts to apply");
    let copy = copy(snapshot)?;
    let blocks = blocks(snapshot)?;
    let hand_set = hand_set(&blocks, copy.as_ref());
    let cleared = blocks
        .iter()
        .filter(|block| block.font().is_some())
        .filter(|block| hand_set_too || !hand_set.iter().any(|set| set.layer == block.layer))
        .collect::<Vec<_>>();
    if copy.as_ref() == Some(series) && cleared.is_empty() {
        return Ok(None);
    }
    Ok(Some(snapshot.patch(|edit| {
        edit.set_project(&ChapterFonts {
            fonts: series.clone(),
        })?;
        for block in &cleared {
            let Some(typography) = block.typography.clone() else {
                continue;
            };
            // As the Inspector's `set_typography` does: the block becomes the user's, and a hand edit
            // stamps the typography as his. The renderer then holds a user typography's writing
            // mode, so the mode Detect inferred from the Japanese art goes back to Auto, as the
            // Inspector shows it, or English could be set vertically.
            let writing_mode = if matches!(typography.origin, Origin::User) {
                typography.writing_mode
            } else {
                None
            };
            edit.promote_entity_to_user(block.layer)?;
            edit.promote_entity_to_user(block.content)?;
            edit.set(
                block.layer,
                &Typography {
                    origin: Origin::User,
                    preferred_font: None,
                    font_weight: None,
                    font_style: None,
                    writing_mode,
                    ..typography
                },
            )?;
        }
        Ok(())
    })?))
}

/// The copy a chapter added to the series starts with. None when the series has no fonts.
pub fn start(snapshot: &Snapshot, series: &TagFonts) -> Result<Option<Patch>> {
    if series.is_empty() {
        return Ok(None);
    }
    Ok(Some(snapshot.patch(|edit| {
        edit.set_project(&ChapterFonts {
            fonts: series.clone(),
        })
    })?))
}

#[cfg(test)]
mod tests {
    use koharu_scene::{
        At, Authored, Cause, Generation, PageDraft, ProducerId, Session, SourceText, Step,
        TextLayout, TextLayoutKind, WritingMode,
    };

    use super::*;
    use crate::tags::TagEdit;

    fn tag_font(font: &str, style: Option<FontStyle>) -> TagFont {
        TagFont {
            font: font.to_owned(),
            weight: None,
            style,
        }
    }

    fn font(name: &str) -> TagFont {
        tag_font(name, None)
    }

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

    async fn commit(session: &mut Session, patch: Option<Patch>) {
        session
            .commit(patch.unwrap(), &Cause::user("Fonts"), Step::Own)
            .await
            .unwrap();
    }

    async fn tag(session: &mut Session, layers: &[EntityId], block_type: BlockType) {
        let patch = tags::edit(
            &session.snapshot(),
            layers,
            &[TagEdit::BlockType(block_type)],
        )
        .unwrap();
        commit(session, patch).await;
    }

    fn content(session: &Session, layer: EntityId) -> EntityId {
        session
            .snapshot()
            .text_layer(layer)
            .unwrap()
            .content()
            .unwrap()
            .id()
    }

    fn lettered(session: &Session, layer: EntityId) -> Option<TagFont> {
        let snapshot = session.snapshot();
        TagFont::of(snapshot.component::<Typography>(layer).unwrap().as_ref())
            .or_else(|| block_font(&snapshot, content(session, layer)).unwrap())
    }

    fn series() -> TagFonts {
        TagFonts {
            dialogue: Some(font("CCWildWords")),
            thought: Some(tag_font("Anime Ace 3 BB", Some(FontStyle::Italic))),
            ..TagFonts::default()
        }
    }

    #[test]
    fn a_tag_left_empty_letters_in_dialogues_font() {
        let fonts = series();
        assert_eq!(fonts.font_for(BlockType::Sfx), Some(&font("CCWildWords")));
        assert_eq!(
            fonts.font_for(BlockType::Thought).unwrap().font,
            "Anime Ace 3 BB"
        );
        assert!(TagFonts::default().font_for(BlockType::Thought).is_none());
        assert!(TagFonts::default().is_empty());
    }

    #[tokio::test]
    async fn a_chapter_with_no_copy_letters_as_before() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None, Some("Bangers")]]).await;
        assert_eq!(lettered(&session, layers[0]), None);
        assert_eq!(
            lettered(&session, layers[1]),
            Some(TagFont {
                font: "Bangers".to_owned(),
                weight: Some(700),
                style: None
            })
        );
    }

    #[tokio::test]
    async fn a_new_chapter_letters_in_its_tags_fonts() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None, None]]).await;
        let patch = start(&session.snapshot(), &series()).unwrap();
        commit(&mut session, patch).await;
        tag(&mut session, &layers[1..], BlockType::Thought).await;
        // The first block reads as its guess, narration, whose font isn't set: dialogue's.
        assert_eq!(lettered(&session, layers[0]), Some(font("CCWildWords")));
        assert_eq!(
            lettered(&session, layers[1]).unwrap().font,
            "Anime Ace 3 BB"
        );
        // A change of type changes its font.
        tag(&mut session, &layers[1..], BlockType::Dialogue).await;
        assert_eq!(lettered(&session, layers[1]), Some(font("CCWildWords")));
    }

    #[tokio::test]
    async fn a_series_with_no_fonts_gives_a_new_chapter_no_copy() {
        let session = Session::memory().await.unwrap();
        assert!(
            start(&session.snapshot(), &TagFonts::default())
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn an_old_chapter_changes_only_when_applied_and_keeps_hand_set_fonts() {
        let mut session = Session::memory().await.unwrap();
        // The Chapter font control gave it one font, and one block another by hand.
        let layers = chapter_of(
            &mut session,
            &[
                &[Some("Wild Words"), Some("Bangers")],
                &[Some("Wild Words")],
            ],
        )
        .await;
        let view = chapter(&session.snapshot()).unwrap();
        assert_eq!(view.copy, None);
        assert_eq!(view.most_common.as_deref(), Some("Wild Words"));
        assert_eq!(view.hand_set, vec![layers[1]]);

        let preview = preview(&session.snapshot(), &series()).unwrap();
        assert_eq!(preview.changes, 2);
        assert_eq!(preview.hand_set.len(), 1);
        let narration = preview
            .rows
            .iter()
            .find(|row| row.block_type == BlockType::Narration)
            .unwrap();
        assert_eq!(narration.changes, 2);
        assert_eq!(narration.after, Some(font("CCWildWords")));

        let patch = apply(&session.snapshot(), &series(), false).unwrap();
        commit(&mut session, patch).await;
        assert_eq!(lettered(&session, layers[0]), Some(font("CCWildWords")));
        assert_eq!(lettered(&session, layers[2]), Some(font("CCWildWords")));
        assert_eq!(lettered(&session, layers[1]).unwrap().font, "Bangers");
        // The rest of its typography stays.
        let typography = session
            .snapshot()
            .component::<Typography>(layers[0])
            .unwrap()
            .unwrap();
        assert_eq!(typography.color, Some([1, 2, 3, 255]));
        assert_eq!(typography.writing_mode, Some(WritingMode::Horizontal));
        // With a copy, a block with a font of its own is the one set by hand, and it keeps that
        // font when its type changes.
        assert_eq!(
            chapter(&session.snapshot()).unwrap().hand_set,
            vec![layers[1]]
        );
        tag(&mut session, &layers[1..2], BlockType::Thought).await;
        assert_eq!(lettered(&session, layers[1]).unwrap().font, "Bangers");
    }

    #[tokio::test]
    async fn the_hand_set_blocks_go_on_their_tags_font_when_ticked() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None, Some("Bangers"), None]]).await;
        let patch = apply(&session.snapshot(), &series(), true).unwrap();
        commit(&mut session, patch).await;
        assert_eq!(lettered(&session, layers[1]), Some(font("CCWildWords")));
        // Applying again changes nothing.
        assert!(
            apply(&session.snapshot(), &series(), false)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn one_undo_puts_the_chapter_back() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[Some("Wild Words")], &[None]]).await;
        let patch = apply(&session.snapshot(), &series(), false).unwrap();
        commit(&mut session, patch).await;
        session.undo(&Cause::user("Undo")).await.unwrap();
        assert_eq!(copy(&session.snapshot()).unwrap(), None);
        assert_eq!(lettered(&session, layers[0]).unwrap().font, "Wild Words");
        assert_eq!(lettered(&session, layers[1]), None);
    }

    #[tokio::test]
    async fn a_changed_series_re_letters_on_the_next_apply() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter_of(&mut session, &[&[None]]).await;
        let patch = start(&session.snapshot(), &series()).unwrap();
        commit(&mut session, patch).await;
        let mut changed = series();
        changed.dialogue = Some(font("Komika"));
        let preview = preview(&session.snapshot(), &changed).unwrap();
        assert_eq!(preview.changes, 1);
        assert_eq!(lettered(&session, layers[0]), Some(font("CCWildWords")));
        let patch = apply(&session.snapshot(), &changed, false).unwrap();
        commit(&mut session, patch).await;
        assert_eq!(lettered(&session, layers[0]), Some(font("Komika")));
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
        edit.set(
            layer,
            &Typography {
                origin: Origin::Generated(generation.clone()),
                preferred_font: Some("Wild Words".to_owned()),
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
        let patch = edit.finish().unwrap();
        session
            .commit(patch, &Cause::user("test"), Step::Own)
            .await
            .unwrap();
        let patch = apply(&session.snapshot(), &series(), false).unwrap();
        commit(&mut session, patch).await;
        let typography = session
            .snapshot()
            .component::<Typography>(layer)
            .unwrap()
            .unwrap();
        assert_eq!(typography.writing_mode, None);
        assert_eq!(typography.preferred_font, None);
        assert!(matches!(typography.origin, Origin::User));
    }

    #[test]
    fn series_fonts_save_every_tag() {
        let json = serde_json::to_string(&series()).unwrap();
        assert_eq!(
            json,
            r#"{"dialogue":{"font":"CCWildWords","weight":null,"style":null},"thought":{"font":"Anime Ace 3 BB","weight":null,"style":"italic"},"narration":null,"sfx":null,"background":null,"offpanel":null}"#
        );
        assert_eq!(serde_json::from_str::<TagFonts>(&json).unwrap(), series());
    }
}
