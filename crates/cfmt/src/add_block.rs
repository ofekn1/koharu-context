//! The Read tool's block: a block for a line Detect missed,
//! of Detect's own kind, so OCR, the canvas and the PSD export treat it as one of Detect's. These are
//! its checks, its patches, its place in the reading order and its mask. `koharu-app`'s `add_block`
//! runs them with OCR and Inpaint as one undo step, for the Read tool and the MCP
//! server.
//!
//! A block Detect found with the wrong box is given a new one the same way ([`replan`], [`rebox`]):
//! the same checks, bubble and cleaning, on the block's own text region, so every read,
//! OCR's crop and the lettering of a block outside a bubble follow it.

use std::{collections::HashMap, io::Cursor};

use anyhow::{Context as _, Result, bail};
use image::{GrayImage, ImageFormat, Luma};
use koharu_pipeline::LayoutBox;
use koharu_scene::{
    AssetInput, AssetMetadata, AssetRole, At, BubbleRegion, DetectionAnalysis, Edit, EntityId,
    FitsTo, FlowsIn, Generation, Geometry, Inside, Origin, PanelRegion, Patch, RasterLayer,
    RasterLayerKind, RecognizedFrom, Region, RegionSpec, Snapshot, TextLayout, TextLayoutKind,
    TextRegion, TextRole, Typography,
};
use serde::{Deserialize, Serialize};
use specta::Type;

/// A box's smallest side, in page pixels.
pub const MIN_SIDE: f64 = 8.0;
/// A box is in a bubble when this share of it is inside the bubble's outline: Detect's share for a
/// line (`DIALOGUE_MASK_CONTAINMENT_THRESHOLD` in upstream's `detection.rs`). Detect measures the
/// line's ink; a box has none, so its area is measured instead.
const BUBBLE_SHARE: f64 = 0.9;
/// How far inside a bubble's outline its box is cleaned: the margin upstream's Inpaint keeps from a
/// bubble's outline when it samples the bubble's inside (`FLAT_FILL_EDGE_MARGIN` in
/// `inpainting.rs`), so a loose box doesn't take the outline with it.
const BUBBLE_MARGIN: f64 = 3.0;
/// Detect writes this mask on every page it runs on, even one it finds no text on.
const DETECTED: &str = "text-mask";
/// The page's removal mask besides Detect's `text-mask`: Inpaint removes both, and the PSD export
/// shows them as one. Detect owns `text-mask`, and an edit of the user's to it would make the next
/// Detect on the page fail, while nothing in the pipeline writes this one.
const REMOVAL_MASK: &str = "coo-mask";
const DIALOGUE: &str = "dev.koharu.text.dialogue";
const FREE_TEXT: &str = "dev.koharu.text.free-text";

/// A box in page pixels, from its top left.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize, Type)]
pub struct PageBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PageBox {
    fn center(self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    fn bounds(self) -> [f64; 4] {
        [self.x, self.y, self.x + self.width, self.y + self.height]
    }
}

/// Whether the box is cleaned.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Clean {
    /// In a bubble, cut to its inside; elsewhere not, since a box on art would smear it.
    #[default]
    Auto,
    /// Cut to its bubble's inside in a bubble, and the whole box elsewhere.
    Yes,
    No,
}

/// What happens to the box's Japanese on the page.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Cleaning {
    /// Cleaned now: the page already has its cleanup.
    Now,
    /// In the page's removal mask, for its Inpaint. Cleaning it first would leave a cleanup on the
    /// page, and Inpaint skips a page that has one, so the rest of the page would never be cleaned.
    AtInpaint,
    No,
}

/// Who adds the block or writes a line ([`crate::lines::write`]): the user, or an
/// agent writing as its own producer, so the Chapter tab can tell the two apart. An added block's
/// Japanese is OCR's either way.
#[derive(Clone, Debug)]
pub enum Author {
    User,
    Agent(Generation),
}

impl Author {
    pub(crate) fn edit(&self, snapshot: &Snapshot) -> Edit {
        match self {
            Self::User => snapshot.edit(),
            Self::Agent(generation) => snapshot.edit_as(generation.clone()),
        }
    }
}

/// Why no block was added, each saying what to do instead.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type, thiserror::Error)]
#[serde(tag = "refusal", rename_all = "snake_case")]
pub enum Refusal {
    /// A region on a page Detect hasn't seen would make Detect skip the page.
    #[error("Run Detect on this page first")]
    NotDetected,
    #[error("The box is outside the page")]
    OutsidePage,
    #[error("The box's center is on block {layer}, which is already there")]
    OnBlock { layer: EntityId },
    #[error("The box is too small: draw it at least {} pixels each way", MIN_SIDE)]
    TooSmall,
    #[error("A job is running: wait for it to finish, or stop it")]
    JobRunning,
}

/// The block a box becomes, before it's added.
#[derive(Clone, Debug)]
pub struct Plan {
    pub page: EntityId,
    /// The box, cut to the page.
    pub area: PageBox,
    /// The bubble Detect found that the box is in.
    pub bubble: Option<EntityId>,
    /// The block it goes in front of in the reading order, or None for the end.
    pub before: Option<EntityId>,
    /// What's cleaned, at the page's size.
    pub mask: Option<GrayImage>,
    pub cleaning: Cleaning,
}

/// What an added block is, for its caller to check: the Read tool selects it, and an agent looks at
/// it and corrects it.
#[derive(Clone, Debug, Serialize, Type)]
pub struct Added {
    /// The block's layer, which names the block everywhere.
    pub layer: EntityId,
    /// The block before it in the reading order, or None when it's the page's first.
    pub after: Option<EntityId>,
    /// Whether it's in a bubble Detect found, and so lettered inside it.
    pub in_bubble: bool,
    /// What OCR read.
    pub japanese: String,
    pub cleaning: Cleaning,
}

/// Checks the box on `page` and plans its block: its bubble, its place in the reading order and
/// what's cleaned. A refusal is a [`Refusal`] error.
pub fn plan(snapshot: &Snapshot, page: EntityId, area: PageBox, clean: Clean) -> Result<Plan> {
    let value = snapshot.page(page)?.page()?;
    if snapshot.asset(page, &AssetRole::new(DETECTED)?)?.is_none() {
        return Err(Refusal::NotDetected.into());
    }
    let area = cut(area, value.width, value.height)?.ok_or(Refusal::OutsidePage)?;
    let blocks = blocks(snapshot, page)?;
    let center = area.center();
    if let Some(block) = blocks.iter().find(|block| inside(center, &block.outline)) {
        return Err(Refusal::OnBlock { layer: block.layer }.into());
    }
    if area.width < MIN_SIDE || area.height < MIN_SIDE {
        return Err(Refusal::TooSmall.into());
    }

    let regions = regions(snapshot, page)?;
    let before = next_block(&regions, &blocks, area, (value.width, value.height));
    planned(snapshot, page, area, clean, &regions, before)
}

/// Checks a new box for `layer`, a block with a text region (Detect's or the Read tool's), and
/// plans it as [`plan`] plans a new block's: its bubble and what's cleaned. The block keeps its
/// place in the reading order. Returns the plan and the block's region, for [`rebox`]. A refusal
/// is a [`Refusal`] error.
pub fn replan(
    snapshot: &Snapshot,
    layer: EntityId,
    area: PageBox,
    clean: Clean,
) -> Result<(Plan, EntityId)> {
    let region = snapshot
        .text_layer(layer)
        .with_context(|| format!("{layer} isn't a text block"))?
        .content()?
        .source_region()?
        .with_context(|| {
            format!(
                "block {layer} has no box Detect found: the user drew it, and its one box is \
                 where it's lettered"
            )
        })?
        .id();
    let mut found = None;
    for page in snapshot.pages() {
        let blocks = blocks(snapshot, page.id())?;
        if blocks.iter().any(|block| block.layer == layer) {
            found = Some((page.id(), blocks));
            break;
        }
    }
    let (page, blocks) = found.with_context(|| format!("block {layer} is on no page"))?;
    let value = snapshot.page(page)?.page()?;
    if snapshot.asset(page, &AssetRole::new(DETECTED)?)?.is_none() {
        return Err(Refusal::NotDetected.into());
    }
    let area = cut(area, value.width, value.height)?.ok_or(Refusal::OutsidePage)?;
    let center = area.center();
    if let Some(block) = blocks
        .iter()
        .find(|block| block.layer != layer && inside(center, &block.outline))
    {
        return Err(Refusal::OnBlock { layer: block.layer }.into());
    }
    if area.width < MIN_SIDE || area.height < MIN_SIDE {
        return Err(Refusal::TooSmall.into());
    }
    let regions = regions(snapshot, page)?;
    Ok((
        planned(snapshot, page, area, clean, &regions, None)?,
        region,
    ))
}

/// The patch that gives `region`, a block's text region, the plan's box. It's the user's whoever
/// asks: a producer can't change what Detect wrote.
pub fn rebox(snapshot: &Snapshot, region: EntityId, plan: &Plan) -> Result<Patch> {
    let area = plan.area;
    Ok(snapshot.patch(|edit| {
        edit.promote_entity_to_user(region)?;
        edit.set(
            region,
            &Geometry::rectangle(area.x, area.y, area.width, area.height),
        )
    })?)
}

/// The plan of a checked box: the bubble it's in and what's cleaned.
fn planned(
    snapshot: &Snapshot,
    page: EntityId,
    area: PageBox,
    clean: Clean,
    regions: &[Found],
    before: Option<EntityId>,
) -> Result<Plan> {
    let value = snapshot.page(page)?.page()?;
    let bubble = containing_bubble(regions, area);
    let (width, height) = (value.width.round() as u32, value.height.round() as u32);
    let mask = match (clean, bubble) {
        (Clean::No, _) | (Clean::Auto, None) => None,
        (Clean::Auto | Clean::Yes, Some(bubble)) => {
            box_mask(width, height, area, Some(&bubble.outline))
        }
        (Clean::Yes, None) => box_mask(width, height, area, None),
    };
    let cleaning = match mask {
        None => Cleaning::No,
        Some(_) if cleaned(snapshot, page)? => Cleaning::Now,
        Some(_) => Cleaning::AtInpaint,
    };
    Ok(Plan {
        page,
        area,
        bubble: bubble.map(|bubble| bubble.entity),
        before,
        mask,
        cleaning,
    })
}

/// The patch that adds the plan's block, with no Japanese for OCR to read: a text region on the box,
/// its text content and its layer, linked as Detect links a line it finds outside a bubble, and
/// lettered in the default style, since nothing guesses its colors from the art as Detect does. A
/// block in a bubble is linked to it by [`link`], after OCR: OCR scoped to a block in a bubble reads
/// the bubble's other lines too. Returns the patch and the block's layer.
pub fn add(snapshot: &Snapshot, plan: &Plan, author: &Author) -> Result<(Patch, EntityId)> {
    let mut edit = author.edit(snapshot);
    edit.observe_subtree(plan.page)?;
    let area = plan.area;
    let region = edit.add_analysis_region::<TextRegion>(
        plan.page,
        At::End,
        &Geometry::rectangle(area.x, area.y, area.width, area.height),
        Some("text".to_owned()),
    )?;
    let content = edit.add_text_content(plan.page, At::End)?;
    let layer = edit.add_text_layer(
        plan.page,
        plan.before.map_or(At::End, At::Before),
        content,
        &TextLayout {
            origin: Origin::User,
            kind: TextLayoutKind::Paragraph,
            angle_degrees: None,
        },
    )?;
    edit.set(
        content,
        &TextRole {
            origin: Origin::User,
            role: FREE_TEXT.to_owned(),
        },
    )?;
    edit.set(
        layer,
        &Typography {
            origin: Origin::User,
            preferred_font: None,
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
    )?;
    edit.relate::<RecognizedFrom>(content, region)?;
    edit.relate::<FitsTo>(layer, region)?;
    Ok((edit.finish()?, layer))
}

/// The patch that links the plan's block to its bubble as Detect links a line it finds there: its
/// region inside the bubble, its layer lettered in the bubble instead of its own box, and its role
/// dialogue, which [`crate::tags::read`] guesses its type from. None outside a bubble.
pub fn link(
    snapshot: &Snapshot,
    plan: &Plan,
    layer: EntityId,
    author: &Author,
) -> Result<Option<Patch>> {
    let Some(bubble) = plan.bubble else {
        return Ok(None);
    };
    let content = snapshot.text_layer(layer)?.content()?;
    let region = content
        .source_region()?
        .with_context(|| format!("block {layer} has no text region"))?
        .id();
    let mut edit = author.edit(snapshot);
    edit.observe_subtree(plan.page)?;
    if let Some(fit) = snapshot.relation_from::<FitsTo>(layer)? {
        edit.remove_relation(fit.id())?;
    }
    edit.relate::<Inside>(region, bubble)?;
    edit.relate::<FlowsIn>(layer, bubble)?;
    edit.set(
        content.id(),
        &TextRole {
            origin: Origin::User,
            role: DIALOGUE.to_owned(),
        },
    )?;
    Ok(Some(edit.finish()?))
}

/// The patch that adds the plan's mask to the page's removal mask, or None when nothing is cleaned.
/// It's the user's whoever adds the block: the mask is the page's, shared by every box on it, and a
/// producer can't change one the user wrote.
pub async fn mask(snapshot: &Snapshot, plan: &Plan) -> Result<Option<Patch>> {
    let Some(mask) = &plan.mask else {
        return Ok(None);
    };
    let role = AssetRole::new(REMOVAL_MASK)?;
    let mut merged = mask.clone();
    if let Some(asset) = snapshot.asset(plan.page, &role)? {
        let previous = image::load_from_memory(&snapshot.read_blob(asset.blob).await?)
            .with_context(|| format!("the page's {REMOVAL_MASK} isn't an image"))?
            .to_luma8();
        if previous.dimensions() != merged.dimensions() {
            bail!(
                "the page's {REMOVAL_MASK} is {:?}, not the page's {:?}",
                previous.dimensions(),
                merged.dimensions()
            );
        }
        for (target, value) in merged.iter_mut().zip(previous.as_raw()) {
            *target = (*target).max(*value);
        }
    }
    let mut edit = snapshot.edit();
    edit.observe_assets(plan.page)?;
    edit.set_asset(
        plan.page,
        &role,
        AssetInput::new(
            png(&merged)?,
            "image/png",
            AssetMetadata {
                width: Some(merged.width()),
                height: Some(merged.height()),
                attributes: Default::default(),
            },
        ),
    )?;
    Ok(Some(edit.finish()?))
}

/// A mask as the PNG Inpaint reads.
pub fn png(mask: &GrayImage) -> Result<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    mask.write_to(&mut bytes, ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

/// The block before `layer` in its page's reading order.
pub fn previous(snapshot: &Snapshot, page: EntityId, layer: EntityId) -> Result<Option<EntityId>> {
    let group = snapshot
        .page(page)?
        .text_group()?
        .context("the page has no text group")?;
    let layers = group.children()?.collect::<Vec<_>>();
    let index = layers
        .iter()
        .position(|candidate| *candidate == layer)
        .with_context(|| format!("block {layer} isn't on the page"))?;
    Ok(index.checked_sub(1).map(|index| layers[index]))
}

/// The box cut to a `width` by `height` page, or None when it's outside.
fn cut(area: PageBox, width: f64, height: f64) -> Result<Option<PageBox>> {
    if ![area.x, area.y, area.width, area.height]
        .iter()
        .all(|value| value.is_finite())
    {
        bail!("the box's coordinates must be finite");
    }
    let left = area.x.min(area.x + area.width).max(0.0);
    let top = area.y.min(area.y + area.height).max(0.0);
    let right = area.x.max(area.x + area.width).min(width);
    let bottom = area.y.max(area.y + area.height).min(height);
    Ok((right > left && bottom > top).then_some(PageBox {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }))
}

/// A text block on the page, with the outline its center is tested against: its text region's for a
/// block Detect or the Read tool made, and its own frame for one the user typed. Not its bubble's, which
/// would refuse a second line in a bubble.
struct Block {
    layer: EntityId,
    region: Option<EntityId>,
    outline: Vec<(f64, f64)>,
}

fn blocks(snapshot: &Snapshot, page: EntityId) -> Result<Vec<Block>> {
    let Some(group) = snapshot.page(page)?.text_group()? else {
        return Ok(Vec::new());
    };
    let mut blocks = Vec::new();
    for layer in group.text_layers()? {
        let region = layer.content()?.source_region()?;
        let geometry = match region {
            Some(region) => Some(region.geometry()?),
            None => snapshot.component::<Geometry>(layer.id())?,
        };
        if let Some(geometry) = geometry {
            blocks.push(Block {
                layer: layer.id(),
                region: region.map(|region| region.id()),
                outline: outline(&geometry),
            });
        }
    }
    Ok(blocks)
}

/// A region Detect's reading order knows: a text region, a bubble or a panel.
pub(crate) struct Found {
    pub entity: EntityId,
    pub label: &'static str,
    pub outline: Vec<(f64, f64)>,
    pub score: f32,
}

pub(crate) fn regions(snapshot: &Snapshot, page: EntityId) -> Result<Vec<Found>> {
    let mut regions = Vec::new();
    for entity in snapshot.descendants(page)? {
        let Some(region) = entity.component::<Region>()? else {
            continue;
        };
        let label = if region.kind == TextRegion::kind() {
            "text"
        } else if region.kind == BubbleRegion::kind() {
            "bubble"
        } else if region.kind == PanelRegion::kind() {
            "panel"
        } else {
            continue;
        };
        let Some(geometry) = entity.component::<Geometry>()? else {
            continue;
        };
        let score = entity
            .component::<DetectionAnalysis>()?
            .and_then(|analysis| {
                analysis
                    .labels
                    .iter()
                    .map(|label| label.confidence)
                    .reduce(f32::max)
            })
            .unwrap_or(0.0);
        let outline = outline(&geometry);
        if outline.len() >= 3 {
            regions.push(Found {
                entity: entity.id(),
                label,
                outline,
                score,
            });
        }
    }
    Ok(regions)
}

/// The smallest bubble the box is inside, as Detect picks a line's bubble.
fn containing_bubble(regions: &[Found], area: PageBox) -> Option<&Found> {
    let box_area = area.width * area.height;
    regions
        .iter()
        .filter(|region| region.label == "bubble")
        .filter(|bubble| {
            // The share of the box inside the bubble's bounds is at least its share inside the
            // outline, so most bubbles are ruled out without sampling.
            let bounds = extents(&bubble.outline);
            intersection(bounds, area.bounds()) / box_area >= BUBBLE_SHARE
                && share_inside(area, &bubble.outline) >= BUBBLE_SHARE
        })
        .min_by(|left, right| polygon_area(&left.outline).total_cmp(&polygon_area(&right.outline)))
}

/// The block that follows the box in Detect's reading order ([`koharu_pipeline::layout_order`]) on
/// a page `width` by `height`, among the blocks as they are, so a block the user dragged elsewhere
/// keeps its place.
fn next_block(
    regions: &[Found],
    blocks: &[Block],
    area: PageBox,
    (width, height): (f64, f64),
) -> Option<EntityId> {
    let mut boxes = crate::order::layout_boxes(regions);
    boxes.push(LayoutBox {
        label: "text",
        bbox: area.bounds().map(|value| value as f32),
        score: 0.0,
    });
    let added = regions.len();
    let layers = blocks
        .iter()
        .filter_map(|block| Some((block.region?, block.layer)))
        .collect::<HashMap<_, _>>();
    koharu_pipeline::layout_order(&boxes, width as f32, height as f32)
        .order
        .into_iter()
        .skip_while(|index| *index != added)
        .skip(1)
        .filter(|index| regions[*index].label == "text")
        .find_map(|index| layers.get(&regions[index].entity).copied())
}

/// The box's pixels to clean, at the page's size: those inside `bubble`, away from its outline, or
/// the whole box outside a bubble. None when there are none.
fn box_mask(
    width: u32,
    height: u32,
    area: PageBox,
    bubble: Option<&[(f64, f64)]>,
) -> Option<GrayImage> {
    let mut mask = GrayImage::new(width, height);
    let mut any = false;
    let [left, top, right, bottom] = area.bounds();
    for y in (top.floor().max(0.0) as u32)..(bottom.ceil() as u32).min(height) {
        for x in (left.floor().max(0.0) as u32)..(right.ceil() as u32).min(width) {
            let point = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let in_box = point.0 >= left && point.0 < right && point.1 >= top && point.1 < bottom;
            let kept = in_box
                && bubble.is_none_or(|outline| {
                    inside(point, outline) && edge_distance(point, outline) >= BUBBLE_MARGIN
                });
            if kept {
                mask.put_pixel(x, y, Luma([u8::MAX]));
                any = true;
            }
        }
    }
    any.then_some(mask)
}

/// Whether the page has been cleaned, as upstream's Inpaint decides it: a cleanup layer with pixels.
/// The series home's *Lettered* reads it too.
pub fn cleaned(snapshot: &Snapshot, page: EntityId) -> Result<bool> {
    let source = AssetRole::new("source")?;
    for child in snapshot.children(page)? {
        if snapshot
            .component::<RasterLayer>(child)?
            .is_some_and(|layer| layer.kind == RasterLayerKind::Cleanup)
            && snapshot.asset(child, &source)?.is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn outline(geometry: &Geometry) -> Vec<(f64, f64)> {
    geometry
        .points
        .iter()
        .map(|point| (point.x, point.y))
        .collect()
}

pub(crate) fn extents(outline: &[(f64, f64)]) -> [f64; 4] {
    outline.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[left, top, right, bottom], &(x, y)| {
            [left.min(x), top.min(y), right.max(x), bottom.max(y)]
        },
    )
}

fn intersection(left: [f64; 4], right: [f64; 4]) -> f64 {
    (left[2].min(right[2]) - left[0].max(right[0])).max(0.0)
        * (left[3].min(right[3]) - left[1].max(right[1])).max(0.0)
}

fn polygon_area(outline: &[(f64, f64)]) -> f64 {
    let mut twice = 0.0;
    let mut previous = outline[outline.len() - 1];
    for &current in outline {
        twice += previous.0 * current.1 - current.0 * previous.1;
        previous = current;
    }
    twice.abs() / 2.0
}

/// The share of the box inside `outline`, sampled on a grid of at most about 4,000 points.
fn share_inside(area: PageBox, outline: &[(f64, f64)]) -> f64 {
    let step = (area.width * area.height / 4096.0).sqrt().max(1.0);
    let (columns, rows) = (
        (area.width / step).ceil() as u32,
        (area.height / step).ceil() as u32,
    );
    let mut count = 0_u32;
    for row in 0..rows {
        for column in 0..columns {
            let point = (
                area.x + (f64::from(column) + 0.5) * area.width / f64::from(columns),
                area.y + (f64::from(row) + 0.5) * area.height / f64::from(rows),
            );
            count += u32::from(inside(point, outline));
        }
    }
    f64::from(count) / f64::from(columns * rows)
}

// As `point_in_polygon` and `polygon_edge_distance_squared` in upstream's `inpainting.rs`, in f64.
fn inside(point: (f64, f64), outline: &[(f64, f64)]) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut previous = outline[outline.len() - 1];
    for &current in outline {
        if (current.1 > point.1) != (previous.1 > point.1) {
            let crossing = (previous.0 - current.0) * (point.1 - current.1)
                / (previous.1 - current.1)
                + current.0;
            if point.0 < crossing {
                inside = !inside;
            }
        }
        previous = current;
    }
    inside
}

fn edge_distance(point: (f64, f64), outline: &[(f64, f64)]) -> f64 {
    let mut minimum = f64::INFINITY;
    let mut start = outline[outline.len() - 1];
    for &end in outline {
        let segment = (end.0 - start.0, end.1 - start.1);
        let length = segment.0 * segment.0 + segment.1 * segment.1;
        let along = if length > 0.0 {
            ((point.0 - start.0) * segment.0 + (point.1 - start.1) * segment.1) / length
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let (dx, dy) = (
            point.0 - (start.0 + segment.0 * along),
            point.1 - (start.1 + segment.1 * along),
        );
        minimum = minimum.min(dx * dx + dy * dy);
        start = end;
    }
    minimum.sqrt()
}

#[cfg(test)]
mod tests {
    use koharu_scene::{Authored, DetectionLabel, PageDraft, ProducerId, Session, SourceText};

    use super::*;
    use crate::tags::{self, BlockType};

    const WIDTH: f64 = 600.0;
    const HEIGHT: f64 = 900.0;

    /// A made-up page Detect has seen: one bubble with a line in it, and a line of narration below.
    struct Page {
        page: EntityId,
        bubble: EntityId,
        /// The bubble's line, at its top.
        dialogue: EntityId,
        /// The narration's line, below the bubble.
        narration: EntityId,
    }

    fn rectangle(left: f64, top: f64, right: f64, bottom: f64) -> Geometry {
        Geometry::rectangle(left, top, right - left, bottom - top)
    }

    fn asset(width: u32, height: u32) -> AssetInput {
        AssetInput::new(
            png(&GrayImage::new(width, height)).unwrap(),
            "image/png",
            AssetMetadata {
                width: Some(width),
                height: Some(height),
                attributes: Default::default(),
            },
        )
    }

    /// A line Detect found, as `write_region` writes one, linked to `bubble` if it's in one.
    fn detected(
        edit: &mut Edit,
        page: EntityId,
        geometry: &Geometry,
        bubble: Option<EntityId>,
    ) -> EntityId {
        let region = edit
            .add_analysis_region::<TextRegion>(page, At::End, geometry, Some("text".to_owned()))
            .unwrap();
        edit.set(
            region,
            &DetectionAnalysis {
                origin: Origin::User,
                labels: vec![DetectionLabel {
                    kind: TextRegion::kind(),
                    confidence: 0.9,
                }],
            },
        )
        .unwrap();
        let content = edit.add_text_content(page, At::End).unwrap();
        edit.set(
            content,
            &SourceText {
                text: Authored::user("…".to_owned()),
                language: None,
            },
        )
        .unwrap();
        let layer = edit
            .add_text_layer(
                page,
                At::End,
                content,
                &TextLayout {
                    origin: Origin::User,
                    kind: TextLayoutKind::Paragraph,
                    angle_degrees: None,
                },
            )
            .unwrap();
        edit.relate::<RecognizedFrom>(content, region).unwrap();
        match bubble {
            Some(bubble) => {
                edit.relate::<Inside>(region, bubble).unwrap();
                edit.relate::<FlowsIn>(layer, bubble).unwrap();
            }
            None => {
                edit.relate::<FitsTo>(layer, region).unwrap();
            }
        }
        layer
    }

    async fn detected_page(session: &mut Session) -> Page {
        let mut page = None;
        let patch = session
            .snapshot()
            .patch(|edit| {
                let id = edit.add_page(PageDraft::new("001", WIDTH, HEIGHT), At::End)?;
                edit.set_asset(id, &AssetRole::new(DETECTED)?, asset(600, 900))?;
                let bubble = edit.add_analysis_region::<BubbleRegion>(
                    id,
                    At::End,
                    &rectangle(300.0, 100.0, 500.0, 400.0),
                    Some("bubble".to_owned()),
                )?;
                let dialogue = detected(
                    edit,
                    id,
                    &rectangle(350.0, 120.0, 450.0, 200.0),
                    Some(bubble),
                );
                let narration = detected(edit, id, &rectangle(100.0, 600.0, 300.0, 650.0), None);
                page = Some(Page {
                    page: id,
                    bubble,
                    dialogue,
                    narration,
                });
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
        page.unwrap()
    }

    fn refusal(result: Result<Plan>) -> Refusal {
        result.unwrap_err().downcast::<Refusal>().unwrap()
    }

    /// Adds and links the box's block as `koharu-app` does, with no OCR. Returns its layer.
    async fn add_block(session: &mut Session, page: EntityId, area: PageBox) -> EntityId {
        let plan = plan(&session.snapshot(), page, area, Clean::Auto).unwrap();
        let (patch, layer) = add(&session.snapshot(), &plan, &Author::User).unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        if let Some(patch) = link(&session.snapshot(), &plan, layer, &Author::User).unwrap() {
            session
                .commit(
                    patch,
                    &koharu_scene::Cause::user("test"),
                    koharu_scene::Step::Own,
                )
                .await
                .unwrap();
        }
        layer
    }

    fn order(session: &Session, page: EntityId) -> Vec<EntityId> {
        session
            .snapshot()
            .page(page)
            .unwrap()
            .text_group()
            .unwrap()
            .unwrap()
            .children()
            .unwrap()
            .collect()
    }

    const IN_BUBBLE: PageBox = PageBox {
        x: 350.0,
        y: 250.0,
        width: 100.0,
        height: 80.0,
    };
    const ON_ART: PageBox = PageBox {
        x: 100.0,
        y: 450.0,
        width: 150.0,
        height: 60.0,
    };

    #[tokio::test]
    async fn refuses_a_page_detect_has_not_seen() {
        let mut session = Session::memory().await.unwrap();
        let patch = session
            .snapshot()
            .patch(|edit| {
                edit.add_page(PageDraft::new("001", WIDTH, HEIGHT), At::End)
                    .map(drop)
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
        let page = session.snapshot().pages().next().unwrap().id();
        assert_eq!(
            refusal(plan(&session.snapshot(), page, ON_ART, Clean::Auto)),
            Refusal::NotDetected
        );
    }

    #[tokio::test]
    async fn refuses_a_box_on_a_block_outside_the_page_or_tiny() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let snapshot = session.snapshot();
        let on_block = PageBox {
            x: 360.0,
            y: 130.0,
            width: 60.0,
            height: 60.0,
        };
        assert_eq!(
            refusal(plan(&snapshot, page.page, on_block, Clean::Auto)),
            Refusal::OnBlock {
                layer: page.dialogue
            }
        );
        // A click on a block selects it too, before its size is refused.
        let click = PageBox {
            x: 200.0,
            y: 620.0,
            width: 1.0,
            height: 1.0,
        };
        assert_eq!(
            refusal(plan(&snapshot, page.page, click, Clean::Auto)),
            Refusal::OnBlock {
                layer: page.narration
            }
        );
        let outside = PageBox {
            x: 700.0,
            y: 100.0,
            width: 50.0,
            height: 50.0,
        };
        assert_eq!(
            refusal(plan(&snapshot, page.page, outside, Clean::Auto)),
            Refusal::OutsidePage
        );
        let tiny = PageBox {
            x: 50.0,
            y: 50.0,
            width: 20.0,
            height: 5.0,
        };
        assert_eq!(
            refusal(plan(&snapshot, page.page, tiny, Clean::Auto)),
            Refusal::TooSmall
        );
        // In a bubble with a line already, a box beside that line is not on it.
        assert!(plan(&snapshot, page.page, IN_BUBBLE, Clean::Auto).is_ok());
    }

    #[tokio::test]
    async fn a_detected_block_takes_a_new_box() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let area = PageBox {
            x: 80.0,
            y: 580.0,
            width: 260.0,
            height: 120.0,
        };
        let (plan, region) =
            replan(&session.snapshot(), page.narration, area, Clean::Auto).unwrap();
        assert_eq!((plan.area, plan.bubble, plan.before), (area, None, None));
        // Its own old box is no reason to refuse; another block's is.
        session
            .commit(
                rebox(&session.snapshot(), region, &plan).unwrap(),
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let snapshot = session.snapshot();
        assert_eq!(
            crate::agent::block_box(&snapshot, page.narration).unwrap(),
            Some([80.0, 580.0, 340.0, 700.0])
        );
        let onto = PageBox {
            x: 360.0,
            y: 130.0,
            width: 80.0,
            height: 60.0,
        };
        assert_eq!(
            replan(&snapshot, page.narration, onto, Clean::Auto)
                .unwrap_err()
                .downcast::<Refusal>()
                .unwrap(),
            Refusal::OnBlock {
                layer: page.dialogue
            }
        );
        // A bigger box in the bubble is cleaned inside it.
        let grown = PageBox {
            x: 330.0,
            y: 110.0,
            width: 140.0,
            height: 200.0,
        };
        let (plan, _) = replan(&snapshot, page.dialogue, grown, Clean::Auto).unwrap();
        assert_eq!(plan.bubble, Some(page.bubble));
        assert!(plan.mask.is_some());
    }

    #[tokio::test]
    async fn a_box_past_the_edge_is_cut_to_the_page() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let past = PageBox {
            x: 550.0,
            y: 800.0,
            width: 100.0,
            height: 200.0,
        };
        let plan = plan(&session.snapshot(), page.page, past, Clean::Auto).unwrap();
        assert_eq!(
            plan.area,
            PageBox {
                x: 550.0,
                y: 800.0,
                width: 50.0,
                height: 100.0
            }
        );
    }

    #[tokio::test]
    async fn in_a_bubble_the_block_is_linked_to_it_with_the_dialogue_role() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let snapshot = session.snapshot();
        let planned = plan(&snapshot, page.page, IN_BUBBLE, Clean::Auto).unwrap();
        assert_eq!(planned.bubble, Some(page.bubble));

        // Before OCR, it's fitted to its own box, so OCR scoped to it reads it alone.
        let (patch, layer) = add(&snapshot, &planned, &Author::User).unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let snapshot = session.snapshot();
        let block = snapshot.text_layer(layer).unwrap();
        let region = block.content().unwrap().source_region().unwrap().unwrap();
        assert_eq!(block.fit_target().unwrap().unwrap().id(), region.id());
        assert!(block.balloon_target().unwrap().is_none());
        assert!(
            block.content().unwrap().source().unwrap().is_none(),
            "left for OCR"
        );
        assert!(
            region.detection().unwrap().is_none(),
            "no Detect score to flag"
        );
        let typography = block.typography().unwrap().unwrap();
        assert!(typography.color.is_none() && typography.stroke_color.is_none());

        let patch = link(&snapshot, &planned, layer, &Author::User)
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
        let snapshot = session.snapshot();
        let block = snapshot.text_layer(layer).unwrap();
        assert!(block.fit_target().unwrap().is_none());
        assert_eq!(block.balloon_target().unwrap().unwrap().id(), page.bubble);
        let inside = snapshot
            .relations_from_as::<Inside>(region.id())
            .map(|relation| relation.value().target)
            .collect::<Vec<_>>();
        assert_eq!(inside, [page.bubble]);
        let listed = tags::chapter(&snapshot).unwrap().remove(0).blocks;
        let listed = listed.iter().find(|listed| listed.layer == layer).unwrap();
        assert_eq!(listed.role.as_deref(), Some(DIALOGUE));
        // The test's bubble is a rectangle, a caption box, so the line starts as narration.
        assert_eq!(listed.tags.block_type, BlockType::Narration);
        assert_eq!(listed.score, None);
    }

    #[tokio::test]
    async fn elsewhere_the_block_fits_its_own_box_as_narration() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let snapshot = session.snapshot();
        let planned = plan(&snapshot, page.page, ON_ART, Clean::Auto).unwrap();
        assert_eq!(planned.bubble, None);
        assert!(
            link(&snapshot, &planned, page.narration, &Author::User)
                .unwrap()
                .is_none()
        );
        let layer = add_block(&mut session, page.page, ON_ART).await;
        let snapshot = session.snapshot();
        let block = snapshot.text_layer(layer).unwrap();
        assert!(block.fit_target().unwrap().is_some());
        let listed = tags::chapter(&snapshot).unwrap().remove(0).blocks;
        let listed = listed.iter().find(|listed| listed.layer == layer).unwrap();
        assert_eq!(listed.tags.block_type, BlockType::Narration);
    }

    #[tokio::test]
    async fn a_box_mostly_outside_its_bubble_is_not_in_it() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        // A fifth of it hangs past the bubble's right edge at 500.
        let loose = PageBox {
            x: 400.0,
            y: 250.0,
            width: 125.0,
            height: 80.0,
        };
        let planned = plan(&session.snapshot(), page.page, loose, Clean::Auto).unwrap();
        assert_eq!(planned.bubble, None);
        assert_eq!(planned.cleaning, Cleaning::No);
    }

    #[tokio::test]
    async fn goes_before_the_block_that_follows_it_in_detects_order() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        // Detect's order: the bubble's line, then the new line under it in the same bubble, then the
        // narration below the bubble.
        let in_bubble = add_block(&mut session, page.page, IN_BUBBLE).await;
        assert_eq!(
            order(&session, page.page),
            [page.dialogue, in_bubble, page.narration]
        );
        assert_eq!(
            previous(&session.snapshot(), page.page, in_bubble).unwrap(),
            Some(page.dialogue)
        );

        // At the bottom, nothing follows it.
        let last = PageBox {
            x: 100.0,
            y: 800.0,
            width: 200.0,
            height: 50.0,
        };
        let last = add_block(&mut session, page.page, last).await;
        assert_eq!(order(&session, page.page).last(), Some(&last));
    }

    #[tokio::test]
    async fn keeps_the_order_the_user_dragged_the_blocks_into() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let snapshot = session.snapshot();
        let group = snapshot
            .page(page.page)
            .unwrap()
            .text_group()
            .unwrap()
            .unwrap();
        let patch = snapshot
            .patch(|edit| edit.move_entity(page.narration, Some(group.id()), At::Start))
            .unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        assert_eq!(order(&session, page.page), [page.narration, page.dialogue]);
        // Detect would read it after the bubble's line and before the narration, so it goes in
        // front of the narration, wherever the user put that.
        let in_bubble = add_block(&mut session, page.page, IN_BUBBLE).await;
        assert_eq!(
            order(&session, page.page),
            [in_bubble, page.narration, page.dialogue]
        );
        assert_eq!(
            previous(&session.snapshot(), page.page, in_bubble).unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn cleans_only_in_a_bubble_cut_to_its_inside() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let snapshot = session.snapshot();
        assert_eq!(
            plan(&snapshot, page.page, ON_ART, Clean::Auto)
                .unwrap()
                .cleaning,
            Cleaning::No
        );
        // A box reaching to the bubble's bottom edge at 400 stops short of its outline.
        let low = PageBox {
            x: 350.0,
            y: 340.0,
            width: 100.0,
            height: 60.0,
        };
        let planned = plan(&snapshot, page.page, low, Clean::Auto).unwrap();
        assert_eq!(planned.bubble, Some(page.bubble));
        assert_eq!(planned.cleaning, Cleaning::AtInpaint);
        let mask = planned.mask.as_ref().unwrap();
        assert_eq!(mask.dimensions(), (600, 900));
        assert_eq!(mask.get_pixel(400, 380)[0], u8::MAX);
        assert_eq!(
            mask.get_pixel(400, 398)[0],
            0,
            "within the outline's margin"
        );
        assert_eq!(mask.get_pixel(400, 330)[0], 0, "above the box");
        assert_eq!(mask.get_pixel(460, 380)[0], 0, "right of the box");

        // `yes` cleans a box on art too, all of it; `no` cleans nothing.
        let yes = plan(&snapshot, page.page, ON_ART, Clean::Yes).unwrap();
        assert_eq!(yes.mask.unwrap().get_pixel(101, 451)[0], u8::MAX);
        let no = plan(&snapshot, page.page, IN_BUBBLE, Clean::No).unwrap();
        assert!(no.mask.is_none() && no.cleaning == Cleaning::No);
    }

    #[tokio::test]
    async fn the_mask_adds_to_the_pages_removal_mask() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let mut before = GrayImage::new(600, 900);
        before.put_pixel(10, 10, Luma([u8::MAX]));
        let patch = session
            .snapshot()
            .patch(|edit| {
                edit.set_asset(
                    page.page,
                    &AssetRole::new(REMOVAL_MASK)?,
                    AssetInput::new(
                        png(&before).unwrap(),
                        "image/png",
                        AssetMetadata {
                            width: Some(600),
                            height: Some(900),
                            attributes: Default::default(),
                        },
                    ),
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

        let planned = plan(&session.snapshot(), page.page, IN_BUBBLE, Clean::Auto).unwrap();
        let patch = mask(&session.snapshot(), &planned).await.unwrap().unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let snapshot = session.snapshot();
        let asset = snapshot
            .asset(page.page, &AssetRole::new(REMOVAL_MASK).unwrap())
            .unwrap()
            .unwrap();
        let after = image::load_from_memory(&snapshot.read_blob(asset.blob).await.unwrap())
            .unwrap()
            .to_luma8();
        assert_eq!(after.get_pixel(10, 10)[0], u8::MAX, "the earlier box stays");
        assert_eq!(
            after.get_pixel(400, 290)[0],
            u8::MAX,
            "the new box is added"
        );
        assert_eq!(asset.origin, Origin::User);
    }

    #[tokio::test]
    async fn cleans_now_once_the_page_has_its_cleanup() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let patch = session
            .snapshot()
            .patch(|edit| {
                let cleanup = edit.add_entity(page.page, At::Start)?;
                edit.set(
                    cleanup,
                    &RasterLayer {
                        origin: Origin::User,
                        name: "Cleanup".to_owned(),
                        kind: RasterLayerKind::Cleanup,
                    },
                )?;
                edit.set_asset(cleanup, &AssetRole::new("source")?, asset(600, 900))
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
        let snapshot = session.snapshot();
        assert_eq!(
            plan(&snapshot, page.page, IN_BUBBLE, Clean::Auto)
                .unwrap()
                .cleaning,
            Cleaning::Now
        );
        assert_eq!(
            plan(&snapshot, page.page, ON_ART, Clean::Auto)
                .unwrap()
                .cleaning,
            Cleaning::No
        );
    }

    #[tokio::test]
    async fn an_agents_block_is_its_own() {
        let mut session = Session::memory().await.unwrap();
        let page = detected_page(&mut session).await;
        let agent = Author::Agent(Generation::new(ProducerId::new("cfmt.agent").unwrap()));
        let snapshot = session.snapshot();
        let planned = plan(&snapshot, page.page, IN_BUBBLE, Clean::Auto).unwrap();
        let (patch, layer) = add(&snapshot, &planned, &agent).unwrap();
        session
            .commit(
                patch,
                &koharu_scene::Cause::user("test"),
                koharu_scene::Step::Own,
            )
            .await
            .unwrap();
        let patch = link(&session.snapshot(), &planned, layer, &agent)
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
        let snapshot = session.snapshot();
        let content = snapshot.text_layer(layer).unwrap().content().unwrap();
        let produced = |origin: &Origin| matches!(origin, Origin::Generated(generation) if generation.producer.as_str() == "cfmt.agent");
        assert!(produced(&content.role().unwrap().unwrap().origin));
        assert!(produced(
            &content
                .source_region()
                .unwrap()
                .unwrap()
                .region()
                .unwrap()
                .origin
        ));
    }
}
