//! What the MCP server needs that doesn't need the app: the agent's own author, the
//! compact chapter read an agent works from, the series' glossary as it reads it, and the page
//! pictures it looks at (each block's box with its number, and one block cut from the art).
//!
//! The agent writes as its own producer, [`PRODUCER`], as Write writes as `cfmt.send`, so "typed by
//! the user" keeps meaning them and the Chapter tab can tell the agent's lines apart. Its line
//! writes are [`crate::lines`]'s, with the agent as their author.

use anyhow::{Context as _, Result, bail};
use image::{Rgba, RgbaImage};
use koharu_scene::{
    At, EntityId, Generation, Geometry, Origin, Patch, ProducerId, Snapshot, SourceText,
    Translation,
};
use serde::Serialize;

use crate::{
    flags::LineFlag,
    font::TagFonts,
    send::{self, ChapterBlock},
    series::{self, Series},
    tags::{self, Flag},
    writeback,
};

/// The agent's producer.
pub const PRODUCER: &str = "cfmt.agent";

/// Upstream's pipeline producers, named in the read by what they are.
const OCR: &str = "dev.koharu.pipeline.ocr";
const TRANSLATE: &str = "dev.koharu.pipeline.translation";

/// The margin `view_block` keeps around a block's box, in page pixels.
pub const BLOCK_MARGIN: f64 = 24.0;

pub fn generation() -> Result<Generation> {
    Ok(Generation::new(ProducerId::new(PRODUCER)?))
}

/// Who wrote a text, as the read names it: `user`, `ocr`, `koharu` (stage 1's Translate), `send`,
/// `agent`, or another producer's own ID.
pub fn writer(origin: &Origin) -> String {
    match origin {
        Origin::User => "user".to_owned(),
        Origin::Generated(owner) => match owner.producer.as_str() {
            OCR => "ocr",
            TRANSLATE => "koharu",
            writeback::PRODUCER => "send",
            PRODUCER => "agent",
            other => other,
        }
        .to_owned(),
    }
}

/// One page of the compact read.
#[derive(Clone, Debug, Serialize)]
pub struct ReadPage {
    pub page: EntityId,
    pub label: String,
    pub width: f64,
    pub height: f64,
    pub lines: Vec<ReadLine>,
}

/// One block, in reading order. `number` is its place on the page from 1, as `view_page` draws it.
/// The usual isn't written out, since most blocks have it: type dialogue, Japanese by OCR and
/// English by Send.
#[derive(Clone, Debug, Serialize)]
pub struct ReadLine {
    pub number: usize,
    pub id: EntityId,
    #[serde(rename = "type", skip_serializing_if = "is_dialogue")]
    pub kind: &'static str,
    pub japanese: String,
    #[serde(skip_serializing_if = "by_ocr")]
    pub japanese_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub english: Option<String>,
    #[serde(skip_serializing_if = "by_send")]
    pub english_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spoken_to: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub talked_about: Vec<String>,
    /// Shown only when off: English already on the page.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_translate: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reviewed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<Flag>,
    /// The flags a check raised for the user (`flag_lines`'), each with its check and note.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flagged: Vec<LineFlag>,
    /// The block's box in page pixels: x, y, width, height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#box: Option<[i64; 4]>,
}

fn is_dialogue(kind: &&'static str) -> bool {
    *kind == tags::BlockType::Dialogue.name()
}

fn by_ocr(writer: &Option<String>) -> bool {
    writer.as_deref().is_none_or(|writer| writer == "ocr")
}

fn by_send(writer: &Option<String>) -> bool {
    writer.as_deref().is_none_or(|writer| writer == "send")
}

/// The open chapter's blocks in reading order, the order the Chapter tab and Send read
/// ([`tags::chapter`]). With `pages` empty, every page.
pub fn read(snapshot: &Snapshot, pages: &[EntityId]) -> Result<Vec<ReadPage>> {
    for page in pages {
        snapshot.page(*page)?;
    }
    let mut read = Vec::new();
    for page in tags::chapter(snapshot)? {
        if !pages.is_empty() && !pages.contains(&page.page) {
            continue;
        }
        let value = snapshot.page(page.page)?.page()?;
        let mut lines = Vec::with_capacity(page.blocks.len());
        for (index, block) in page.blocks.into_iter().enumerate() {
            let japanese_by = snapshot
                .component::<SourceText>(block.content)?
                .map(|source| writer(&source.text.origin));
            let english_by = snapshot
                .component::<Translation>(block.content)?
                .map(|translation| writer(&translation.text.origin));
            lines.push(ReadLine {
                number: index + 1,
                id: block.layer,
                kind: block.tags.block_type.name(),
                japanese: block.source,
                japanese_by,
                english: block.translation,
                english_by,
                speaker: block.tags.speaker,
                spoken_to: block.tags.addressee,
                talked_about: block.tags.refers_to,
                no_translate: !block.tags.translate,
                reviewed: block.tags.reviewed,
                flags: block.flags,
                flagged: block.line_flags,
                r#box: block.area.map(|[left, top, right, bottom]| {
                    [
                        left.round() as i64,
                        top.round() as i64,
                        (right - left).round() as i64,
                        (bottom - top).round() as i64,
                    ]
                }),
            });
        }
        read.push(ReadPage {
            page: page.page,
            label: value.label,
            width: value.width,
            height: value.height,
            lines,
        });
    }
    Ok(read)
}

/// A series' Characters & Terms as the agent reads them. `english` is the one English Send uses.
/// One change to it reaches every later Send.
#[derive(Clone, Debug, Serialize)]
pub struct Glossary {
    pub series: String,
    pub title: String,
    /// Two or three sentences of who and where, which Send gets with the translation notes and
    /// style.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The window's *Personal notes*: the user's own, which can run ahead of most chapters, so
    /// Send never gets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synopsis: Option<String>,
    /// The window's *Translation notes*, which Send gets with the summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// How the series' English is written, which Send follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// The font per tag its chapters letter in.
    #[serde(skip_serializing_if = "TagFonts::is_empty")]
    pub fonts: TagFonts,
    pub characters: Vec<GlossaryCharacter>,
    pub terms: Vec<GlossaryTerm>,
}

/// A character. Its `id` is what a line's speaker, spoken to and talked about tags hold.
#[derive(Clone, Debug, Serialize)]
pub struct GlossaryCharacter {
    pub id: String,
    pub japanese: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    pub gender: series::Gender,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub english: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(flatten)]
    pub chapter: InChapter,
}

#[derive(Clone, Debug, Serialize)]
pub struct GlossaryTerm {
    pub id: String,
    pub japanese: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<series::Category>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub english: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(flatten)]
    pub chapter: InChapter,
}

/// An entry in the open chapter, when the glossary is its series'.
#[derive(Clone, Debug, Default, Serialize)]
pub struct InChapter {
    /// Lines it comes up in, by Send's own match (the Send panel's count).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    /// Pinned to go with every Send, even where it doesn't come up.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub always_send: bool,
}

/// The series' glossary, with each entry's lines in `blocks` when they're the open chapter's.
pub fn glossary(series: &Series, blocks: Option<&[ChapterBlock]>) -> Glossary {
    let lines = blocks.map(|blocks| send::appearances(series, blocks));
    let chapter = |id: &str, always_send| InChapter {
        lines: lines
            .as_ref()
            .map(|lines| lines.get(id).copied().unwrap_or(0)),
        always_send,
    };
    let given = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
    Glossary {
        series: series.series.clone(),
        title: series.display_title().to_owned(),
        summary: given(&series.summary),
        synopsis: given(&series.synopsis),
        notes: given(&series.notes),
        style: given(&series.style),
        fonts: series.fonts.clone(),
        characters: series
            .characters
            .iter()
            .map(|character| GlossaryCharacter {
                id: character.id.clone(),
                japanese: character.names_ja.clone(),
                reading: given(&character.reading),
                gender: character.gender,
                english: given(&character.english),
                note: given(&character.note),
                chapter: chapter(&character.id, character.always_send),
            })
            .collect(),
        terms: series
            .terms
            .iter()
            .map(|term| GlossaryTerm {
                id: term.id.clone(),
                japanese: term.source_ja.clone(),
                category: term.category,
                english: given(&term.english),
                note: given(&term.note),
                chapter: chapter(&term.id, term.always_send),
            })
            .collect(),
    }
}

/// A block's box in page pixels (left, top, right, bottom): its Detect region's, which is what OCR
/// read, or its own geometry for a block the user drew. None for a block with neither.
pub fn block_box(snapshot: &Snapshot, layer: EntityId) -> Result<Option<[f64; 4]>> {
    let region = snapshot.text_layer(layer)?.content()?.source_region()?;
    let geometry = match region {
        Some(region) => Some(region.geometry()?),
        None => snapshot.component::<Geometry>(layer)?,
    };
    Ok(geometry.and_then(|geometry| {
        let extents = geometry.points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |[left, top, right, bottom], point| {
                [
                    left.min(point.x),
                    top.min(point.y),
                    right.max(point.x),
                    bottom.max(point.y),
                ]
            },
        );
        (extents[0] < extents[2] && extents[1] < extents[3]).then_some(extents)
    }))
}

/// The patch that puts `page`'s text blocks in `order`, which must name each of them once: the
/// MCP server's `set_reading_order`, in `read_chapter`'s terms, so an agent needs no text
/// group ID. Only the blocks out of place move, each made the user's own with the group, as a drag
/// in the layer list makes them (`Project::move_layer`).
pub fn reading_order(snapshot: &Snapshot, page: EntityId, order: &[EntityId]) -> Result<Patch> {
    let group = snapshot
        .page(page)?
        .text_group()?
        .context("the page has no text blocks")?;
    let mut now = group
        .text_layers()?
        .map(|layer| layer.id())
        .collect::<Vec<_>>();
    if let Some(stranger) = order.iter().find(|layer| !now.contains(layer)) {
        bail!("{stranger} isn't a text block on that page");
    }
    if let Some(twice) = order
        .iter()
        .enumerate()
        .find_map(|(index, layer)| order[..index].contains(layer).then_some(layer))
    {
        bail!("{twice} is listed twice");
    }
    let missing = now
        .iter()
        .filter(|layer| !order.contains(layer))
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        bail!(
            "give every block on the page, in the order to read them: {} left out ({})",
            missing.len(),
            missing.join(", ")
        );
    }
    if now == order {
        bail!("the page's blocks are in that order already");
    }
    let group = group.id();
    Ok(snapshot.patch(|edit| {
        edit.promote_entity_to_user(group)?;
        for (index, layer) in order.iter().enumerate() {
            if now[index] == *layer {
                continue;
            }
            edit.promote_entity_to_user(*layer)?;
            edit.move_entity(*layer, Some(group), At::Before(now[index]))?;
            now.retain(|other| other != layer);
            now.insert(index, *layer);
        }
        Ok(())
    })?)
}

const BOX: Rgba<u8> = Rgba([230, 30, 60, 255]);
const LABEL: Rgba<u8> = Rgba([255, 255, 255, 255]);

/// The picture `view_page` shows: `region` of a page (left, top, right, bottom, in page pixels),
/// or the whole page, cut from `image`, a picture of a page `page` (width, height) pixels in size,
/// and scaled to `longest` pixels on its longer side, so a small region comes out enlarged.
/// Answers the picture and the part of the page it shows, in page pixels.
pub fn view(
    image: &RgbaImage,
    page: [f64; 2],
    region: Option<[f64; 4]>,
    longest: u32,
) -> Result<(RgbaImage, [f64; 4])> {
    let [page_width, page_height] = page;
    if page_width <= 0.0 || page_height <= 0.0 || image.width() == 0 || image.height() == 0 {
        bail!("the page has no size");
    }
    let [left, top, right, bottom] = region.unwrap_or([0.0, 0.0, page_width, page_height]);
    let [left, top, right, bottom] = [
        left.max(0.0),
        top.max(0.0),
        right.min(page_width),
        bottom.min(page_height),
    ];
    if left >= right || top >= bottom {
        bail!("the region is outside the page");
    }
    let scale = f64::from(image.width()) / page_width;
    let cut = |start: f64, end: f64, size: u32| {
        let start = ((start * scale).floor() as u32).min(size - 1);
        let end = ((end * scale).ceil() as u32).clamp(start + 1, size);
        (start, end)
    };
    let (x0, x1) = cut(left, right, image.width());
    let (y0, y1) = cut(top, bottom, image.height());
    let picture = image::DynamicImage::ImageRgba8(
        image::imageops::crop_imm(image, x0, y0, x1 - x0, y1 - y0).to_image(),
    )
    .resize(longest, longest, image::imageops::FilterType::Lanczos3)
    .to_rgba8();
    Ok((
        picture,
        [x0, y0, x1, y1].map(|value| f64::from(value) / scale),
    ))
}

/// Draws each numbered box (left, top, right, bottom, in page pixels) on `image`, a picture of
/// `shown`, the part of its page it shows (left, top, right, bottom, in page pixels): the outline,
/// and the number on a filled tab at its top left. A box the picture cuts keeps only the edges
/// inside it, and its tab stays in the picture.
pub fn draw_boxes(image: &mut RgbaImage, shown: [f64; 4], boxes: &[(usize, [f64; 4])]) {
    let [shown_left, shown_top, shown_right, _] = shown;
    if shown_right <= shown_left {
        return;
    }
    let scale = f64::from(image.width()) / (shown_right - shown_left);
    let (width, height) = (i64::from(image.width()), i64::from(image.height()));
    let long = image.width().max(image.height());
    let line = i64::from((long / 512).max(2));
    let dot = (long / 340).max(2);
    for (number, [left, top, right, bottom]) in boxes {
        let [left, right] = [*left, *right].map(|x| ((x - shown_left) * scale).round() as i64);
        let [top, bottom] = [*top, *bottom].map(|y| ((y - shown_top) * scale).round() as i64);
        if right < 0 || bottom < 0 || left >= width || top >= height {
            continue;
        }
        for offset in 0..line {
            outline(
                image,
                left + offset,
                top + offset,
                right - offset,
                bottom - offset,
            );
        }
        let digits = number.to_string();
        let tab_width = (digits.len() as u32 * 4 + 1) * dot;
        let tab_height = 7 * dot;
        let tab_left = left.max(0) as u32;
        let tab_top = (top - i64::from(tab_height)).max(0) as u32;
        fill(
            image,
            tab_left,
            tab_top,
            tab_left + tab_width,
            tab_top + tab_height,
            BOX,
        );
        for (index, digit) in digits.bytes().enumerate() {
            glyph(
                image,
                tab_left + (index as u32 * 4 + 1) * dot,
                tab_top + dot,
                dot,
                digit - b'0',
            );
        }
    }
}

/// `block` (left, top, right, bottom, in page pixels) cut from `image`, a picture of a page
/// `page_width` pixels wide, at full size with [`BLOCK_MARGIN`] around it.
pub fn crop_block(image: &RgbaImage, page_width: f64, block: [f64; 4]) -> Result<RgbaImage> {
    if page_width <= 0.0 {
        bail!("the page has no width");
    }
    let scale = f64::from(image.width()) / page_width;
    let [left, top, right, bottom] = [
        block[0] - BLOCK_MARGIN,
        block[1] - BLOCK_MARGIN,
        block[2] + BLOCK_MARGIN,
        block[3] + BLOCK_MARGIN,
    ]
    .map(|value| (value * scale).round().max(0.0) as u32);
    let right = right.min(image.width());
    let bottom = bottom.min(image.height());
    if left >= right || top >= bottom {
        bail!("the block is outside its page's image");
    }
    Ok(image::imageops::crop_imm(image, left, top, right - left, bottom - top).to_image())
}

fn fill(image: &mut RgbaImage, left: u32, top: u32, right: u32, bottom: u32, color: Rgba<u8>) {
    for y in top..bottom.min(image.height()) {
        for x in left..right.min(image.width()) {
            image.put_pixel(x, y, color);
        }
    }
}

/// A box's edges, those inside `image`: a box the picture cuts has no edge drawn at the cut.
fn outline(image: &mut RgbaImage, left: i64, top: i64, right: i64, bottom: i64) {
    if left >= right || top >= bottom {
        return;
    }
    let (width, height) = (i64::from(image.width()), i64::from(image.height()));
    let span =
        |start: i64, end: i64, size: i64| (start.clamp(0, size) as u32, end.clamp(0, size) as u32);
    let (x0, x1) = span(left, right + 1, width);
    let (y0, y1) = span(top, bottom + 1, height);
    for y in [top, bottom] {
        if (0..height).contains(&y) {
            fill(image, x0, y as u32, x1, y as u32 + 1, BOX);
        }
    }
    for x in [left, right] {
        if (0..width).contains(&x) {
            fill(image, x as u32, y0, x as u32 + 1, y1, BOX);
        }
    }
}

/// A 3×5 digit, each row's three bits from the left.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

fn glyph(image: &mut RgbaImage, left: u32, top: u32, dot: u32, digit: u8) {
    for (row, bits) in DIGITS[usize::from(digit)].iter().enumerate() {
        for column in 0..3u32 {
            if bits & (0b100 >> column) != 0 {
                let x = left + column * dot;
                let y = top + row as u32 * dot;
                fill(image, x, y, x + dot, y + dot, LABEL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use koharu_scene::{At, Authored, PageDraft, Session, TextLayout, TextLayoutKind};

    use super::*;
    use crate::{
        add_block::Author,
        lines::{self, Field, LineEdit},
    };

    /// One 800×1200 page with a block per source, OCR's, each with a box 100 px down from the last.
    async fn page(session: &mut Session, sources: &[&str]) -> Vec<EntityId> {
        let mut blocks = Vec::new();
        let patch = session
            .snapshot()
            .patch(|edit| {
                let page = edit.add_page(PageDraft::new("001", 800.0, 1200.0), At::End)?;
                for index in 0..sources.len() {
                    let content = edit.add_text_content(page, At::End)?;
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
                        &Geometry::rectangle(50.0, 100.0 * index as f64 + 50.0, 200.0, 80.0),
                    )?;
                    blocks.push((layer, content));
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
        // OCR's read, as the OCR stage writes it.
        let ocr = Generation::new(ProducerId::new(OCR).unwrap());
        let mut edit = session.snapshot().edit_as(ocr.clone());
        for ((_, content), source) in blocks.iter().zip(sources) {
            edit.set(
                *content,
                &SourceText {
                    text: Authored::generated((*source).to_owned(), ocr.clone()),
                    language: None,
                },
            )
            .unwrap();
        }
        session
            .commit(
                edit.finish().unwrap(),
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        // Send's English on each, as Write writes it.
        let send = Generation::new(ProducerId::new(writeback::PRODUCER).unwrap());
        let mut edit = session.snapshot().edit_as(send.clone());
        for (_, content) in &blocks {
            edit.set(
                *content,
                &Translation {
                    text: Authored::generated("Wrong".to_owned(), send.clone()),
                    language: None,
                },
            )
            .unwrap();
        }
        session
            .commit(
                edit.finish().unwrap(),
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        blocks.into_iter().map(|(layer, _)| layer).collect()
    }

    #[tokio::test]
    async fn the_read_numbers_blocks_in_order_with_their_writers_and_boxes() {
        let mut session = Session::memory().await.unwrap();
        page(&mut session, &["一", "二"]).await;
        let read = read(&session.snapshot(), &[]).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!((read[0].width, read[0].height), (800.0, 1200.0));
        let lines = &read[0].lines;
        assert_eq!(
            lines.iter().map(|line| line.number).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(lines[1].japanese, "二");
        assert_eq!(lines[1].japanese_by.as_deref(), Some("ocr"));
        assert_eq!(lines[1].english_by.as_deref(), Some("send"));
        assert_eq!(lines[1].r#box, Some([50, 150, 200, 80]));
    }

    #[tokio::test]
    async fn a_pages_blocks_are_put_in_the_order_given() {
        let mut session = Session::memory().await.unwrap();
        let blocks = page(&mut session, &["一", "二", "三", "四"]).await;
        let page = read(&session.snapshot(), &[]).unwrap()[0].page;
        let order = [blocks[2], blocks[0], blocks[1], blocks[3]];
        session
            .commit(
                reading_order(&session.snapshot(), page, &order).unwrap(),
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let lines = &read(&session.snapshot(), &[]).unwrap()[0].lines;
        assert_eq!(lines.iter().map(|line| line.id).collect::<Vec<_>>(), order);
        assert_eq!(
            lines
                .iter()
                .map(|line| line.japanese.as_str())
                .collect::<Vec<_>>(),
            ["三", "一", "二", "四"]
        );

        // The same order again, a block left out, one twice and a stranger are all refused.
        let snapshot = session.snapshot();
        assert!(reading_order(&snapshot, page, &order).is_err());
        assert!(reading_order(&snapshot, page, &order[..3]).is_err());
        assert!(reading_order(&snapshot, page, &[order[0], order[0], order[1], order[2]]).is_err());
        assert!(reading_order(&snapshot, page, &[order[0], order[1], order[2], page]).is_err());
    }

    fn line(layer: EntityId, field: Field, text: &str) -> LineEdit {
        LineEdit {
            layer,
            field,
            text: text.to_owned(),
        }
    }

    /// `edit` as the MCP server's `set_lines` writes it, once what another author held is taken.
    fn agent_write(snapshot: &Snapshot, edit: &LineEdit) -> Result<Patch> {
        let changes = lines::changes(snapshot, std::slice::from_ref(edit))?;
        lines::write(snapshot, &changes, &Author::Agent(generation()?))
    }

    async fn commit(session: &mut Session, patch: Patch) -> Result<()> {
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn the_agent_replaces_ocrs_japanese_as_itself() {
        let mut session = Session::memory().await.unwrap();
        let layer = page(&mut session, &["誤読"]).await[0];
        let japanese = line(layer, Field::Japanese, "正しい");
        // OCR's own: the agent's patch alone is refused.
        let alone = match agent_write(&session.snapshot(), &japanese) {
            Ok(patch) => commit(&mut session, patch).await.is_err(),
            Err(_) => true,
        };
        assert!(alone);
        // So OCR's Japanese is taken, with Send's English, which can't stay alone.
        let taken = lines::release(&session.snapshot(), &japanese).unwrap();
        assert!(!taken.patch.is_empty());
        let english = taken
            .english
            .expect("Send's English is taken with OCR's Japanese");
        commit(&mut session, taken.patch).await.unwrap();
        let patch = agent_write(&session.snapshot(), &japanese).unwrap();
        commit(&mut session, patch).await.unwrap();
        let patch = lines::restore(&session.snapshot(), layer, &english).unwrap();
        commit(&mut session, patch).await.unwrap();
        let snapshot = session.snapshot();
        let lines = &read(&snapshot, &[]).unwrap()[0].lines;
        assert_eq!(lines[0].japanese, "正しい");
        assert_eq!(lines[0].japanese_by.as_deref(), Some("agent"));
        assert_eq!(lines[0].english.as_deref(), Some("Wrong"));
        assert_eq!(lines[0].english_by.as_deref(), Some("send"));
        // The Japanese is the agent's now: nothing to take for a second fix. Send's English is
        // taken alone, leaving the Japanese.
        let again = line(layer, Field::Japanese, "もう一度");
        assert!(lines::release(&snapshot, &again).unwrap().patch.is_empty());
        let english = line(layer, Field::English, "Right");
        let taken = lines::release(&snapshot, &english).unwrap();
        assert!(taken.english.is_none());
        commit(&mut session, taken.patch).await.unwrap();
        let patch = agent_write(&session.snapshot(), &english).unwrap();
        commit(&mut session, patch).await.unwrap();
        let lines = &read(&session.snapshot(), &[]).unwrap()[0].lines;
        assert_eq!(lines[0].english_by.as_deref(), Some("agent"));
        assert_eq!(lines[0].japanese_by.as_deref(), Some("agent"));
    }

    #[tokio::test]
    async fn the_agents_edits_are_refused_together_with_every_reason() {
        let mut session = Session::memory().await.unwrap();
        let layers = page(&mut session, &["一", "二"]).await;
        let snapshot = session.snapshot();
        let fine = line(layers[1], Field::English, "Two");
        assert_eq!(
            lines::every_change(&snapshot, std::slice::from_ref(&fine))
                .unwrap()
                .len(),
            1
        );
        let refused = lines::every_change(
            &snapshot,
            &[
                fine.clone(),
                line(layers[0], Field::English, "Wrong"),
                line(layers[0], Field::Japanese, " "),
                fine,
                line(EntityId::new(), Field::English, "Who"),
            ],
        )
        .unwrap_err()
        .to_string();
        assert!(refused.starts_with("nothing was written: 4 of the 5 edits refused"));
        for why in [
            "english has that text already",
            "japanese would lose its Japanese",
            "english is edited twice",
            "isn't a text block of this chapter",
        ] {
            assert!(refused.contains(why), "{refused}");
        }
    }

    #[test]
    fn boxes_are_drawn_at_the_pictures_scale_and_a_crop_keeps_its_margin() {
        // A 400 px picture of an 800 px page: everything at half size.
        let mut picture = RgbaImage::from_pixel(400, 600, Rgba([255, 255, 255, 255]));
        draw_boxes(
            &mut picture,
            [0.0, 0.0, 800.0, 1200.0],
            &[(12, [100.0, 200.0, 300.0, 400.0])],
        );
        assert_eq!(*picture.get_pixel(50, 150), BOX);
        assert_eq!(*picture.get_pixel(100, 125), Rgba([255, 255, 255, 255]));
        assert_eq!(*picture.get_pixel(150, 199), BOX);
        let crop = crop_block(&picture, 800.0, [100.0, 200.0, 300.0, 400.0]).unwrap();
        assert_eq!((crop.width(), crop.height()), (124, 124));
        assert!(crop_block(&picture, 800.0, [900.0, 1300.0, 950.0, 1350.0]).is_err());
    }

    #[test]
    fn a_region_is_cut_from_the_page_and_enlarged_with_its_boxes() {
        // A 400 px picture of an 800 x 1200 page, black where page x >= 400.
        let picture = RgbaImage::from_fn(400, 600, |x, _| match x < 200 {
            true => Rgba([255, 255, 255, 255]),
            false => Rgba([0, 0, 0, 255]),
        });
        let (whole, shown) = view(&picture, [800.0, 1200.0], None, 1024).unwrap();
        assert_eq!((whole.width(), whole.height()), (683, 1024));
        assert_eq!(shown, [0.0, 0.0, 800.0, 1200.0]);

        // 200 x 100 page pixels straddling the black edge: enlarged to 1024 wide.
        let region = [300.0, 500.0, 500.0, 600.0];
        let (mut zoomed, shown) = view(&picture, [800.0, 1200.0], Some(region), 1024).unwrap();
        assert_eq!(shown, region);
        assert_eq!((zoomed.width(), zoomed.height()), (1024, 512));
        assert_eq!(zoomed.get_pixel(100, 256)[0], 255);
        assert_eq!(zoomed.get_pixel(900, 256)[0], 0);

        // A box from page x 350 to 600 and y 450 to 550 starts above the region: its top edge
        // is cut, its sides and bottom are drawn at the region's scale (5.12 px a page pixel).
        draw_boxes(&mut zoomed, shown, &[(3, [350.0, 450.0, 600.0, 550.0])]);
        assert_eq!(*zoomed.get_pixel(256, 100), BOX);
        assert_eq!(*zoomed.get_pixel(400, 256), BOX);
        assert_ne!(*zoomed.get_pixel(400, 100), BOX);
        assert_ne!(*zoomed.get_pixel(256, 300), BOX);
        // Its number's tab moves down into the picture.
        assert_eq!(*zoomed.get_pixel(257, 1), BOX);

        // Clipped to the page, and refused off it.
        let (_, shown) = view(
            &picture,
            [800.0, 1200.0],
            Some([700.0, 1100.0, 900.0, 1300.0]),
            1024,
        )
        .unwrap();
        assert_eq!(shown, [700.0, 1100.0, 800.0, 1200.0]);
        assert!(
            view(
                &picture,
                [800.0, 1200.0],
                Some([900.0, 0.0, 950.0, 50.0]),
                1024
            )
            .is_err()
        );
    }

    #[test]
    fn the_glossary_counts_the_open_chapters_lines() {
        let mut series = Series::new("test", Some("Test".into()));
        series.characters.push(series::Character {
            id: "tomo".into(),
            names_ja: vec!["トモ".into()],
            reading: None,
            gender: series::Gender::Male,
            english: Some("Tomo".into()),
            note: Some(" ".into()),
            always_send: false,
        });
        series.terms.push(series::Term {
            id: "sanctum".into(),
            source_ja: vec!["聖域".into()],
            english: None,
            note: None,
            always_send: true,
            category: None,
        });
        let block = |source: &str| ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page: 1,
            source: source.to_owned(),
            held: None,
            tags: tags::Tags::guess(Some("dev.koharu.text.dialogue")),
        };
        let blocks = [block("トモ！"), block("トモ、来て"), block("はい")];

        let read = serde_json::to_value(glossary(&series, Some(&blocks))).unwrap();
        assert_eq!(
            read["characters"][0],
            serde_json::json!({
                "id": "tomo", "japanese": ["トモ"], "gender": "male", "english": "Tomo", "lines": 2,
            })
        );
        assert_eq!(
            read["terms"][0],
            serde_json::json!({
                "id": "sanctum", "japanese": ["聖域"], "lines": 0, "always_send": true,
            })
        );

        let elsewhere = serde_json::to_value(glossary(&series, None)).unwrap();
        assert!(elsewhere["characters"][0].get("lines").is_none());
    }

    #[test]
    fn the_glossary_gives_the_series_text_that_is_filled_in() {
        let mut series = Series::new("test", Some("Test".into()));
        series.summary = Some("Tomo guards the sanctum.".into());
        series.synopsis = Some("  ".into());
        series.style = Some("- Spelling: US.".into());

        let read = serde_json::to_value(glossary(&series, None)).unwrap();
        assert_eq!(read["summary"], "Tomo guards the sanctum.");
        assert_eq!(read["style"], "- Spelling: US.");
        assert!(read.get("synopsis").is_none());
        assert!(read.get("notes").is_none());
    }
}
