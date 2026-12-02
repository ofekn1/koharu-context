//! Copy and paste of text blocks, for a sound effect or sign that repeats: the copy holds what a
//! block letters as (its box, layout, typography and visibility) and what it says (its Japanese,
//! English, role and tags), taken when it's copied, so editing or deleting the original afterwards
//! doesn't change what's pasted.
//!
//! A pasted block is a typed block, as the Text tool's are: its own frame, with no text region or
//! bubble link, so it letters in the box it was copied with on any page. It keeps its Japanese, so
//! Send and the checks read the same source as the original, and it starts unreviewed. Pasted
//! blocks go at the end of the page's reading order, in the order they were copied.

use anyhow::Result;
use koharu_scene::{
    At, Authored, EntityId, Geometry, Origin, Patch, Point, Snapshot, SourceText, TextLayout,
    TextLayoutKind, TextRole, Translation, Typography, Visibility,
};

use crate::tags::Tags;

/// How far a block pasted on the page it was copied from is moved, right and down, in page pixels,
/// so it doesn't hide its original.
const SAME_PAGE_OFFSET: f64 = 24.0;

/// Copied blocks, kept by the open chapter until the next copy.
#[derive(Clone, Debug)]
pub struct Clip {
    /// The page the blocks were copied from.
    page: EntityId,
    blocks: Vec<Copied>,
}

#[derive(Clone, Debug)]
struct Copied {
    frame: Geometry,
    kind: TextLayoutKind,
    angle_degrees: Option<f32>,
    typography: Option<Typography>,
    visibility: Option<Visibility>,
    source: Option<SourceText>,
    translation: Option<Translation>,
    role: Option<TextRole>,
    tags: Option<Tags>,
}

/// Copies the text blocks among `layers` on `page`, in the order given. Layers that aren't text
/// blocks, and blocks with no box to letter in, are left out. None when no block was copied.
pub fn copy(snapshot: &Snapshot, page: EntityId, layers: &[EntityId]) -> Result<Option<Clip>> {
    let mut blocks = Vec::new();
    for &layer in layers {
        let Ok(text) = snapshot.text_layer(layer) else {
            continue;
        };
        let Some(frame) = text.frame()? else {
            continue;
        };
        let layout = text.layout()?;
        let content = text.content()?;
        blocks.push(Copied {
            frame,
            kind: layout.kind,
            angle_degrees: layout.angle_degrees,
            typography: text.typography()?,
            visibility: text.visibility()?,
            source: content.source()?,
            translation: content.translation()?,
            role: content.role()?,
            tags: snapshot.component::<Tags>(content.id())?,
        });
    }
    Ok((!blocks.is_empty()).then_some(Clip { page, blocks }))
}

/// The patch that adds the clip's blocks to `page` as the user's, and the new blocks' layers. On
/// the page they were copied from, they're moved off their originals; on any page, a box that
/// would hang off the page is moved back inside it.
pub fn paste(snapshot: &Snapshot, page: EntityId, clip: &Clip) -> Result<(Patch, Vec<EntityId>)> {
    let size = snapshot.page(page)?.page()?;
    let offset = if page == clip.page {
        SAME_PAGE_OFFSET
    } else {
        0.0
    };
    let mut layers = Vec::with_capacity(clip.blocks.len());
    let patch = snapshot.patch(|edit| {
        for block in &clip.blocks {
            let content = edit.add_text_content(page, At::End)?;
            if let Some(source) = &block.source {
                edit.set(
                    content,
                    &SourceText {
                        text: Authored::user(source.text.value.clone()),
                        language: source.language.clone(),
                    },
                )?;
            }
            if let Some(translation) = &block.translation {
                edit.set(
                    content,
                    &Translation {
                        text: Authored::user(translation.text.value.clone()),
                        language: translation.language.clone(),
                    },
                )?;
            }
            if let Some(role) = &block.role {
                edit.set(
                    content,
                    &TextRole {
                        origin: Origin::User,
                        role: role.role.clone(),
                    },
                )?;
            }
            if let Some(tags) = &block.tags {
                edit.set(
                    content,
                    &Tags {
                        reviewed: false,
                        ..tags.clone()
                    },
                )?;
            }
            let layer = edit.add_text_layer(
                page,
                At::End,
                content,
                &TextLayout {
                    origin: Origin::User,
                    kind: block.kind,
                    angle_degrees: block.angle_degrees,
                },
            )?;
            edit.set(
                layer,
                &placed(&block.frame, offset, size.width, size.height),
            )?;
            if let Some(typography) = &block.typography {
                // The renderer holds a user typography's writing mode, so a mode Detect inferred
                // from the Japanese art goes back to Auto, as the series' fonts do it, or the
                // English would be set vertically.
                let writing_mode = match typography.origin {
                    Origin::User => typography.writing_mode,
                    _ => None,
                };
                edit.set(
                    layer,
                    &Typography {
                        origin: Origin::User,
                        writing_mode,
                        ..typography.clone()
                    },
                )?;
            }
            if let Some(visibility) = &block.visibility {
                edit.set(
                    layer,
                    &Visibility {
                        origin: Origin::User,
                        ..visibility.clone()
                    },
                )?;
            }
            layers.push(layer);
        }
        Ok(())
    })?;
    Ok((patch, layers))
}

/// `frame` moved by `offset` right and down, then back inside a `width` by `height` page as far as
/// it fits, as the user's own frame.
fn placed(frame: &Geometry, offset: f64, width: f64, height: f64) -> Geometry {
    let xs = || frame.points.iter().map(|point| point.x + offset);
    let ys = || frame.points.iter().map(|point| point.y + offset);
    let shift = |low: f64, high: f64, side: f64| {
        if high > side {
            (side - high).max(-low)
        } else if low < 0.0 {
            -low
        } else {
            0.0
        }
    };
    let dx = shift(
        xs().fold(f64::INFINITY, f64::min),
        xs().fold(f64::NEG_INFINITY, f64::max),
        width,
    );
    let dy = shift(
        ys().fold(f64::INFINITY, f64::min),
        ys().fold(f64::NEG_INFINITY, f64::max),
        height,
    );
    Geometry {
        origin: Origin::User,
        points: frame
            .points
            .iter()
            .map(|point| Point {
                x: point.x + offset + dx,
                y: point.y + offset + dy,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(geometry: &Geometry) -> [f64; 4] {
        let xs = geometry.points.iter().map(|point| point.x);
        let ys = geometry.points.iter().map(|point| point.y);
        [
            xs.clone().fold(f64::INFINITY, f64::min),
            ys.clone().fold(f64::INFINITY, f64::min),
            xs.fold(f64::NEG_INFINITY, f64::max),
            ys.fold(f64::NEG_INFINITY, f64::max),
        ]
    }

    #[test]
    fn a_box_is_moved_back_onto_a_smaller_page() {
        let frame = Geometry::rectangle(900.0, 10.0, 200.0, 100.0);
        assert_eq!(
            bounds(&placed(&frame, 0.0, 1000.0, 1400.0)),
            [800.0, 10.0, 1000.0, 110.0]
        );
    }

    #[test]
    fn a_box_on_its_own_page_is_moved_off_its_original() {
        let frame = Geometry::rectangle(100.0, 100.0, 50.0, 50.0);
        assert_eq!(
            bounds(&placed(&frame, SAME_PAGE_OFFSET, 1000.0, 1400.0)),
            [124.0, 124.0, 174.0, 174.0]
        );
    }

    #[test]
    fn a_box_wider_than_the_page_keeps_its_left_edge_on_it() {
        let frame = Geometry::rectangle(0.0, 0.0, 1200.0, 100.0);
        assert_eq!(
            bounds(&placed(&frame, 0.0, 1000.0, 1400.0)),
            [0.0, 0.0, 1200.0, 100.0]
        );
    }
}
