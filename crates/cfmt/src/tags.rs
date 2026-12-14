//! Stage 2's tags: our own component on each text block, beside Koharu's source
//! text, translation and role, so they save with the project, go through Koharu's undo and can't
//! drift from the blocks.
//!
//! The scene keeps component kinds it doesn't know (`koharu_scene::schema` leaves extension
//! components to their own crate), so the tags need no change to upstream's scene. They sit on the
//! block's text content entity, where Koharu keeps its role. A block with no tags yet reads as the
//! guess from that role, [`Tags::guess`], and from the shape of Detect's bubble: [`read`].
//!
//! The fields are the prototype's (`cfmt.schema.BlockLabel`), so the labels export maps them one
//! to one.

use std::collections::BTreeSet;

use anyhow::{Context as _, Result, bail};
use koharu_scene::{
    Component, EntityId, Geometry, Inside, Patch, Point, Snapshot, ValidationContext,
};
use revision::revisioned;
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::flags::LineFlag;

const MAX_ID: usize = 256;
const MAX_NAMES: usize = 64;

/// Below this, Detect's score flags a block, as the prototype's pre-fill did.
pub const LOW_SCORE: f32 = 0.4;

/// The prototype's block types. The variants are stored by position, so new ones go at the end and
/// none is ever removed or reordered.
#[revisioned(revision = 1)]
#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize, Type,
)]
#[serde(rename_all = "snake_case")]
pub enum BlockType {
    Dialogue,
    Thought,
    Narration,
    Sfx,
    Background,
    Offpanel,
    NotText,
}

impl BlockType {
    /// The prototype's name for it, as `series.json`'s labels and Send's tags spell it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dialogue => "dialogue",
            Self::Thought => "thought",
            Self::Narration => "narration",
            Self::Sfx => "sfx",
            Self::Background => "background",
            Self::Offpanel => "offpanel",
            Self::NotText => "not_text",
        }
    }
}

#[revisioned(revision = 1)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
pub struct Tags {
    pub block_type: BlockType,
    /// Off for text already in English, as in the prototype.
    pub translate: bool,
    /// A character ID from `series.json`, or `unknown` or `multiple`.
    pub speaker: Option<String>,
    /// Characters spoken to.
    pub addressee: Vec<String>,
    /// Characters talked about in the third person, including dropped subjects.
    pub refers_to: Vec<String>,
    pub reviewed: bool,
}

impl Component for Tags {
    const KIND: &'static str = "cfmt.tags";

    fn validate(&self, _context: &ValidationContext<'_>) -> koharu_scene::Result<()> {
        let id_ok = |id: &String| !id.trim().is_empty() && id.len() <= MAX_ID && !id.contains('\0');
        let ok = self.speaker.as_ref().is_none_or(id_ok)
            && [&self.addressee, &self.refers_to]
                .iter()
                .all(|ids| ids.len() <= MAX_NAMES && ids.iter().all(id_ok));
        if ok {
            Ok(())
        } else {
            Err(koharu_scene::Error::Invalid(
                "the tags name an invalid character ID".into(),
            ))
        }
    }
}

impl Tags {
    /// What a block starts as: `dialogue` for Koharu's text role `dialogue`, a box inside a bubble,
    /// `sfx` for a sound effect Detect found ([`koharu_pipeline::SOUND_EFFECT_ROLE`]), and
    /// `narration` for the rest, as the prototype's pre-fill guessed text outside a bubble.
    #[must_use]
    pub fn guess(role: Option<&str>) -> Self {
        let block_type = match role {
            Some(koharu_pipeline::SOUND_EFFECT_ROLE) => BlockType::Sfx,
            Some(role) if role.rsplit('.').next() == Some("dialogue") => BlockType::Dialogue,
            _ => BlockType::Narration,
        };
        Self {
            block_type,
            translate: true,
            speaker: None,
            addressee: Vec::new(),
            refers_to: Vec::new(),
            reviewed: false,
        }
    }

    pub fn apply(&mut self, edit: &TagEdit) {
        let toggle = |ids: &mut Vec<String>, id: &str, on: bool| {
            let id = id.trim();
            ids.retain(|listed| listed != id);
            if on && !id.is_empty() {
                ids.push(id.to_owned());
            }
        };
        match edit {
            TagEdit::BlockType(block_type) => self.block_type = *block_type,
            TagEdit::Translate(on) => self.translate = *on,
            TagEdit::Speaker(speaker) => {
                self.speaker = speaker
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned);
            }
            TagEdit::Addressee { character, on } => toggle(&mut self.addressee, character, *on),
            TagEdit::RefersTo { character, on } => toggle(&mut self.refers_to, character, *on),
            TagEdit::Reviewed(on) => self.reviewed = *on,
        }
    }

    /// The characters the tags name: the speaker, and who is spoken to and about.
    pub fn characters(&self) -> BTreeSet<&str> {
        self.speaker
            .iter()
            .chain(&self.addressee)
            .chain(&self.refers_to)
            .map(String::as_str)
            .collect()
    }
}

/// One change to a block's tags. Spoken to and talked about change one character at a time, so two
/// quick clicks can't undo each other.
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TagEdit {
    BlockType(BlockType),
    Translate(bool),
    Speaker(Option<String>),
    Addressee { character: String, on: bool },
    RefersTo { character: String, on: bool },
    Reviewed(bool),
}

/// Why a block is worth a look before the rest: Koharu's doubts (the user's call, 2026-10-20). Koharu
/// records no OCR scores, so none of the prototype's OCR flags carry over.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    /// Detect scored it below [`LOW_SCORE`]: often a sweat mark or a bit of art.
    LowScore,
    /// Letters or digits but no Japanese: English already, so Translate off, or misread art.
    NoJapanese,
}

/// The prototype's `textfix.JAPANESE_LETTER`: kana, full and half width, and kanji.
pub(crate) fn japanese(character: char) -> bool {
    matches!(character,
        '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{FF66}'..='\u{FF9D}'
        | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{3005}' | '\u{3006}')
}

pub fn flags(source: &str, score: Option<f32>) -> Vec<Flag> {
    let mut flags = Vec::new();
    if score.is_some_and(|score| score < LOW_SCORE) {
        flags.push(Flag::LowScore);
    }
    if !source.chars().any(japanese) && source.chars().any(char::is_alphanumeric) {
        flags.push(Flag::NoJapanese);
    }
    flags
}

/// A text block, as stage 2 sees it.
#[derive(Clone, Debug, Serialize, Type)]
pub struct Block {
    /// The text layer: what the editor selects.
    pub layer: EntityId,
    /// Its text content, where the tags are.
    pub content: EntityId,
    pub page: EntityId,
    pub role: Option<String>,
    pub source: String,
    pub translation: Option<String>,
    pub tags: Tags,
    /// False while the block still reads as its guess.
    pub tagged: bool,
    /// Detect's score for the region the text was read from.
    pub score: Option<f32>,
    pub flags: Vec<Flag>,
    /// The flags a check raised on it ([`crate::flags`]), oldest first.
    pub line_flags: Vec<LineFlag>,
    /// Its box (left, top, right, bottom, in page pixels), as [`crate::agent::block_box`] gives it:
    /// where `view_page` and Review's reading-order switch put its number.
    pub area: Option<[f64; 4]>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct PageBlocks {
    pub page: EntityId,
    pub label: String,
    pub blocks: Vec<Block>,
}

/// How much of its bounding box a bubble's outline must fill for a block in it to start as
/// `narration`: a caption box, not a balloon. Counted on two chapters reviewed by hand
/// (492 blocks): at 0.98 the boxes held 12 lines the user made narration, 11 thought
/// and no dialogue, so the guess saves 12 changes and adds none. At 0.97 it adds 2, and below 0.96
/// rounded balloons of dialogue come in. A box can't tell narration from thought; narration is what
/// text outside a bubble starts as already.
const BOX_FILL: f64 = 0.98;

/// The tags on a text content entity, or the guess when it has none: from its role, and narration
/// for the text Detect found in a bubble that is a caption box ([`BOX_FILL`]).
pub fn read(snapshot: &Snapshot, content: EntityId) -> Result<(Tags, bool)> {
    if let Some(tags) = snapshot.component::<Tags>(content)? {
        return Ok((tags, true));
    }
    let text = snapshot.text_content(content)?;
    let role = text.role()?;
    let mut tags = Tags::guess(role.as_ref().map(|role| role.role.as_str()));
    if tags.block_type == BlockType::Dialogue
        && let Some(region) = text.source_region()?
    {
        let boxed = snapshot
            .relations_from_as::<Inside>(region.id())
            .map(|relation| snapshot.component::<Geometry>(relation.value().target))
            .collect::<koharu_scene::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .any(|outline| fill(&outline.points) >= BOX_FILL);
        if boxed {
            tags.block_type = BlockType::Narration;
        }
    }
    Ok((tags, false))
}

/// The share of its bounding box an outline fills: 1 for a rectangle, about 0.79 for an ellipse.
fn fill(points: &[Point]) -> f64 {
    let twice = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(point, next)| point.x * next.y - next.x * point.y)
        .sum::<f64>();
    let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
    let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for point in points {
        (left, top) = (left.min(point.x), top.min(point.y));
        (right, bottom) = (right.max(point.x), bottom.max(point.y));
    }
    let bounds = (right - left) * (bottom - top);
    if bounds > 0.0 {
        twice.abs() / 2.0 / bounds
    } else {
        0.0
    }
}

/// Every page's text blocks, in reading order: the pages in order, and each page's text layers in
/// layer order, which is the order Koharu translates them in.
pub fn chapter(snapshot: &Snapshot) -> Result<Vec<PageBlocks>> {
    snapshot
        .pages()
        .map(|page| {
            let mut blocks = Vec::new();
            if let Some(group) = page.text_group()? {
                for layer in group.text_layers()? {
                    let content = layer.content()?;
                    let (tags, tagged) = read(snapshot, content.id())?;
                    let source = content
                        .source()?
                        .map(|source| source.text.value)
                        .unwrap_or_default();
                    let score = match content.source_region()? {
                        Some(region) => region.detection()?.and_then(|detection| {
                            detection
                                .labels
                                .iter()
                                .map(|label| label.confidence)
                                .reduce(f32::max)
                        }),
                        None => None,
                    };
                    blocks.push(Block {
                        layer: layer.id(),
                        content: content.id(),
                        page: page.id(),
                        role: content.role()?.map(|role| role.role),
                        flags: flags(&source, score),
                        line_flags: crate::flags::read(snapshot, content.id())?,
                        source,
                        translation: content
                            .translation()?
                            .map(|translation| translation.text.value),
                        tags,
                        tagged,
                        score,
                        area: crate::agent::block_box(snapshot, layer.id())?,
                    });
                }
            }
            Ok(PageBlocks {
                page: page.id(),
                label: page.page()?.label,
                blocks,
            })
        })
        .collect()
}

/// The patch that applies `edits`, in order, to each layer's block: one undo step for all of them,
/// or None when it changes nothing. It doesn't make the blocks the user's own, as Koharu's own edits
/// do, so tagging changes nothing about how Koharu treats a block. A block that still reads as its
/// guess takes the tags even when the edit leaves them the same: that confirms the guess.
pub fn edit(snapshot: &Snapshot, layers: &[EntityId], edits: &[TagEdit]) -> Result<Option<Patch>> {
    let lines = layers
        .iter()
        .map(|layer| (*layer, edits.to_vec()))
        .collect::<Vec<_>>();
    edit_each(snapshot, &lines)
}

/// As [`edit`], with each layer's own edits: the MCP server's `set_tags`, which tags many lines
/// differently in one undo step.
pub fn edit_each(snapshot: &Snapshot, lines: &[(EntityId, Vec<TagEdit>)]) -> Result<Option<Patch>> {
    if lines.is_empty() || lines.iter().any(|(_, edits)| edits.is_empty()) {
        bail!("nothing to tag");
    }
    let mut changed = Vec::new();
    for (layer, edits) in lines {
        let content = snapshot
            .text_layer(*layer)
            .and_then(|layer| layer.content())
            .with_context(|| format!("{layer} isn't a text block"))?
            .id();
        let (before, tagged) = read(snapshot, content)?;
        let mut tags = before.clone();
        for edit in edits {
            tags.apply(edit);
        }
        if !tagged || tags != before {
            changed.push((content, tags));
        }
    }
    if changed.is_empty() {
        return Ok(None);
    }
    Ok(Some(snapshot.patch(|edit| {
        for (content, tags) in &changed {
            edit.set(*content, tags)?;
        }
        Ok(())
    })?))
}

impl Block {
    /// Flagged as Review's filter has it, the window's `flagged` in `tags.ts`: a check's flag, or
    /// Koharu's doubts while the line isn't reviewed.
    pub fn flagged(&self) -> bool {
        !self.line_flags.is_empty() || (!self.tags.reviewed && !self.flags.is_empty())
    }
}

/// What marking the chapter reviewed did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChapterReview {
    pub marked: usize,
    /// The lines not reviewed yet that it left for the user, flagged.
    pub flagged: usize,
}

/// The patch that marks every line of the chapter reviewed but the flagged ones, as one undo step,
/// or None when no line is left to mark. A flag asks the user to look at the line, so a press for
/// the whole chapter doesn't wave it through.
pub fn review_chapter(snapshot: &Snapshot) -> Result<Option<(Patch, ChapterReview)>> {
    let (flagged, marked): (Vec<Block>, Vec<Block>) = chapter(snapshot)?
        .into_iter()
        .flat_map(|page| page.blocks)
        .filter(|block| !block.tags.reviewed)
        .partition(Block::flagged);
    if marked.is_empty() {
        return Ok(None);
    }
    let layers = marked.iter().map(|block| block.layer).collect::<Vec<_>>();
    let review = ChapterReview {
        marked: layers.len(),
        flagged: flagged.len(),
    };
    Ok(edit(snapshot, &layers, &[TagEdit::Reviewed(true)])?.map(|patch| (patch, review)))
}

#[cfg(test)]
mod tests {
    use koharu_scene::{
        At, Authored, Origin, PageDraft, Session, SourceText, TextLayout, TextLayoutKind, TextRole,
        Translation,
    };

    use super::*;

    /// A page with one text block per role, in this order. Returns the layers.
    async fn page(session: &mut Session, roles: &[Option<&str>]) -> Vec<EntityId> {
        let mut layers = Vec::new();
        let patch = session
            .snapshot()
            .patch(|edit| {
                let page = edit.add_page(PageDraft::new("001", 800.0, 1200.0), At::End)?;
                for (index, role) in roles.iter().enumerate() {
                    let content = edit.add_text_content(page, At::End)?;
                    edit.set(
                        content,
                        &SourceText {
                            text: Authored::user(format!("line {index}")),
                            language: None,
                        },
                    )?;
                    if let Some(role) = role {
                        edit.set(
                            content,
                            &TextRole {
                                origin: Origin::User,
                                role: (*role).to_owned(),
                            },
                        )?;
                    }
                    layers.push(edit.add_text_layer(
                        page,
                        At::End,
                        content,
                        &TextLayout {
                            origin: Origin::User,
                            kind: TextLayoutKind::Paragraph,
                            angle_degrees: None,
                        },
                    )?);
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
        layers
    }

    async fn tag(
        session: &mut Session,
        layers: &[EntityId],
        edits: &[TagEdit],
    ) -> koharu_scene::Commit {
        let patch = edit(&session.snapshot(), layers, edits).unwrap().unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap()
    }

    fn blocks(session: &Session) -> Vec<Block> {
        chapter(&session.snapshot())
            .unwrap()
            .into_iter()
            .flat_map(|page| page.blocks)
            .collect()
    }

    #[tokio::test]
    async fn an_untagged_block_reads_as_the_guess_from_its_role() {
        let mut session = Session::memory().await.unwrap();
        page(
            &mut session,
            &[
                Some("dev.koharu.text.dialogue"),
                Some("dev.koharu.text.free-text"),
                Some(koharu_pipeline::SOUND_EFFECT_ROLE),
                None,
            ],
        )
        .await;
        let blocks = blocks(&session);
        let types = blocks
            .iter()
            .map(|block| block.tags.block_type)
            .collect::<Vec<_>>();
        assert_eq!(
            types,
            [
                BlockType::Dialogue,
                BlockType::Narration,
                BlockType::Sfx,
                BlockType::Narration
            ]
        );
        assert!(
            blocks
                .iter()
                .all(|block| !block.tagged && block.tags.translate && !block.tags.reviewed)
        );
    }

    #[tokio::test]
    async fn blocks_come_in_page_and_layer_order() {
        let mut session = Session::memory().await.unwrap();
        let first = page(&mut session, &[None, None]).await;
        let second = page(&mut session, &[None]).await;
        let layers = blocks(&session)
            .into_iter()
            .map(|block| block.layer)
            .collect::<Vec<_>>();
        assert_eq!(layers, [first, second].concat());
    }

    #[tokio::test]
    async fn edits_apply_in_order_as_one_undo_step() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &[Some("dev.koharu.text.dialogue"), None]).await;
        let commit = tag(
            &mut session,
            &layers,
            &[
                TagEdit::BlockType(BlockType::Thought),
                TagEdit::Speaker(Some("tomo".into())),
                TagEdit::Addressee {
                    character: "lily".into(),
                    on: true,
                },
                TagEdit::Addressee {
                    character: "anna".into(),
                    on: true,
                },
                TagEdit::Addressee {
                    character: "lily".into(),
                    on: false,
                },
                TagEdit::Reviewed(true),
            ],
        )
        .await;
        for block in blocks(&session) {
            assert!(block.tagged);
            assert_eq!(block.tags.block_type, BlockType::Thought);
            assert_eq!(block.tags.speaker.as_deref(), Some("tomo"));
            assert_eq!(block.tags.addressee, ["anna"]);
            assert!(block.tags.reviewed);
        }
        session
            .revert(vec![commit.revision], &koharu_scene::Cause::user("test"))
            .await
            .unwrap();
        assert!(blocks(&session).iter().all(|block| !block.tagged));
    }

    #[tokio::test]
    async fn a_blank_speaker_clears_it() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &[None]).await;
        tag(
            &mut session,
            &layers,
            &[TagEdit::Speaker(Some("tomo".into()))],
        )
        .await;
        tag(
            &mut session,
            &layers,
            &[TagEdit::Speaker(Some("  ".into()))],
        )
        .await;
        assert_eq!(blocks(&session)[0].tags.speaker, None);
    }

    #[tokio::test]
    async fn tags_survive_koharu_editing_the_block() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &[None]).await;
        tag(&mut session, &layers, &[TagEdit::Reviewed(true)]).await;
        let content = blocks(&session)[0].content;
        let patch = session
            .snapshot()
            .patch(|edit| {
                edit.promote_entity_to_user(content)?;
                edit.set(
                    content,
                    &Translation {
                        text: Authored::user("Hello".to_owned()),
                        language: None,
                    },
                )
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
        let block = &blocks(&session)[0];
        assert!(block.tags.reviewed);
        assert_eq!(block.translation.as_deref(), Some("Hello"));
    }

    #[tokio::test]
    async fn tags_save_with_the_project() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("ch.khrproj");
        let layers = {
            let mut session = Session::create(&path).await.unwrap();
            let layers = page(&mut session, &[None]).await;
            tag(
                &mut session,
                &layers,
                &[TagEdit::RefersTo {
                    character: "tomo".into(),
                    on: true,
                }],
            )
            .await;
            layers
        };
        let session = Session::open(&path).await.unwrap();
        let block = &blocks(&session)[0];
        assert_eq!(block.layer, layers[0]);
        assert_eq!(block.tags.refers_to, ["tomo"]);
    }

    #[tokio::test]
    async fn only_text_blocks_take_tags() {
        let mut session = Session::memory().await.unwrap();
        page(&mut session, &[None]).await;
        let page = session.snapshot().pages().next().unwrap().id();
        assert!(edit(&session.snapshot(), &[page], &[TagEdit::Reviewed(true)]).is_err());
    }

    #[tokio::test]
    async fn an_edit_that_changes_nothing_makes_no_patch() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &[Some("dev.koharu.text.dialogue")]).await;
        let confirm = [TagEdit::BlockType(BlockType::Dialogue)];
        tag(&mut session, &layers, &confirm).await;
        assert!(blocks(&session)[0].tagged);
        assert!(
            edit(&session.snapshot(), &layers, &confirm)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn each_line_takes_its_own_tags_in_one_step() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &[None, None]).await;
        let lines = [
            (
                layers[0],
                vec![
                    TagEdit::Speaker(Some("tomo".into())),
                    TagEdit::Reviewed(true),
                ],
            ),
            (layers[1], vec![TagEdit::BlockType(BlockType::Sfx)]),
        ];
        let patch = edit_each(&session.snapshot(), &lines).unwrap().unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let blocks = blocks(&session);
        assert_eq!(blocks[0].tags.speaker.as_deref(), Some("tomo"));
        assert!(blocks[0].tags.reviewed);
        assert_eq!(blocks[0].tags.block_type, BlockType::Narration);
        assert_eq!(blocks[1].tags.block_type, BlockType::Sfx);
        assert!(!blocks[1].tags.reviewed);
        assert!(edit_each(&session.snapshot(), &[(layers[0], Vec::new())]).is_err());
    }

    #[tokio::test]
    async fn reviewing_the_chapter_leaves_the_flagged_lines() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &[None, None, None, None]).await;
        // Japanese in all but the last, whose `line 3` stays Koharu's doubt.
        let snapshot = session.snapshot();
        let contents = layers[..3]
            .iter()
            .map(|layer| snapshot.text_layer(*layer).unwrap().content().unwrap().id())
            .collect::<Vec<_>>();
        let japanese = snapshot
            .patch(|edit| {
                for content in &contents {
                    edit.set(
                        *content,
                        &SourceText {
                            text: Authored::user("テスト".to_owned()),
                            language: None,
                        },
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let cause = koharu_scene::Cause::user("test");

        session
            .commit(japanese, &cause, koharu_scene::Step::Own)
            .await
            .unwrap();
        tag(&mut session, &layers[..1], &[TagEdit::Reviewed(true)]).await;
        let flag = crate::flags::raise(
            &session.snapshot(),
            layers[1],
            crate::flags::Check::Agent,
            "look",
        )
        .unwrap();
        session
            .commit(flag, &cause, koharu_scene::Step::Own)
            .await
            .unwrap();

        let (patch, review) = review_chapter(&session.snapshot()).unwrap().unwrap();
        assert_eq!(
            review,
            ChapterReview {
                marked: 1,
                flagged: 2
            }
        );
        session
            .commit(patch, &cause, koharu_scene::Step::Own)
            .await
            .unwrap();
        let reviewed = blocks(&session)
            .iter()
            .map(|block| block.tags.reviewed)
            .collect::<Vec<_>>();
        assert_eq!(reviewed, [true, false, true, false]);
        assert!(review_chapter(&session.snapshot()).unwrap().is_none());
    }

    #[test]
    fn flags_are_koharus_doubts() {
        assert_eq!(flags("トモ！", Some(0.39)), [Flag::LowScore]);
        assert_eq!(flags("OK", Some(0.95)), [Flag::NoJapanese]);
        assert_eq!(flags("ＯＫ ２", None), [Flag::NoJapanese]);
        assert!(flags("……！？", Some(0.4)).is_empty());
        assert!(flags("々", None).is_empty());
    }

    #[tokio::test]
    async fn a_line_in_a_caption_box_starts_as_narration() {
        use koharu_scene::{BubbleRegion, RecognizedFrom, TextRegion};

        let outline = |points: &[(f64, f64)]| Geometry {
            origin: Origin::User,
            points: points.iter().map(|&(x, y)| Point { x, y }).collect(),
        };
        let mut session = Session::memory().await.unwrap();
        let layers = page(
            &mut session,
            &[
                Some("dev.koharu.text.dialogue"),
                Some("dev.koharu.text.dialogue"),
                Some("dev.koharu.text.dialogue"),
            ],
        )
        .await;
        let snapshot = session.snapshot();
        let page = snapshot.pages().next().unwrap().id();
        let caption = outline(&[(0.0, 0.0), (200.0, 0.0), (200.0, 300.0), (0.0, 300.0)]);
        // A balloon: a hexagon round the line, about 0.75 of its box.
        let balloon = outline(&[
            (300.0, 150.0),
            (350.0, 0.0),
            (450.0, 0.0),
            (500.0, 150.0),
            (450.0, 300.0),
            (350.0, 300.0),
        ]);
        let patch = snapshot
            .patch(|edit| {
                for (index, bubble) in [&caption, &balloon, &caption].into_iter().enumerate() {
                    let bubble = edit.add_analysis_region::<BubbleRegion>(
                        page,
                        At::End,
                        bubble,
                        Some("bubble".to_owned()),
                    )?;
                    let region = edit.add_analysis_region::<TextRegion>(
                        page,
                        At::End,
                        &Geometry::rectangle(20.0, 20.0, 40.0, 100.0),
                        Some("text".to_owned()),
                    )?;
                    let content = snapshot.text_layer(layers[index])?.content()?.id();
                    edit.relate::<RecognizedFrom>(content, region)?;
                    edit.relate::<Inside>(region, bubble)?;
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
        // The user's own type stays, even in a box.
        let tagged = edit(
            &session.snapshot(),
            &layers[2..],
            &[TagEdit::BlockType(BlockType::Dialogue)],
        )
        .unwrap()
        .unwrap();
        session
            .commit(
                tagged,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let read = blocks(&session)
            .into_iter()
            .map(|block| (block.tags.block_type, block.tagged))
            .collect::<Vec<_>>();
        assert_eq!(
            read,
            [
                (BlockType::Narration, false),
                (BlockType::Dialogue, false),
                (BlockType::Dialogue, true),
            ]
        );
    }

    #[test]
    fn a_blank_character_is_never_added() {
        let mut tags = Tags::guess(None);
        tags.apply(&TagEdit::RefersTo {
            character: " ".into(),
            on: true,
        });
        assert!(tags.refers_to.is_empty());
    }
}
