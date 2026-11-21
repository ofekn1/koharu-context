//! Where Detect's reading order was a guess, so an agent checking a chapter's reading order
//! views only the pages it could be wrong on. The guesses are [`koharu_pipeline::layout_order`]'s
//! own ([`koharu_pipeline::LayoutOrder::guesses`]), over the page's regions as they're stored, so
//! there's no second rule for reading order.

use anyhow::Result;
use koharu_pipeline::LayoutBox;
use koharu_scene::{EntityId, Snapshot};
use serde::Serialize;

use crate::add_block::{self, Found};

/// A page with at least one guess.
#[derive(Clone, Debug, Serialize)]
pub struct PageGuesses {
    pub page: EntityId,
    pub label: String,
    /// Each guess's blocks, in the order Detect gave them.
    pub guesses: Vec<Vec<GuessBlock>>,
}

/// A block by `read_chapter`'s number on its page and ID.
#[derive(Clone, Debug, Serialize)]
pub struct GuessBlock {
    pub number: usize,
    pub id: EntityId,
}

/// The pages where Detect's order was a guess, in page order. A guess is about two or more blocks;
/// a block the user drew has no region Detect's order knows, so it's in none.
pub fn guesses(snapshot: &Snapshot, pages: &[EntityId]) -> Result<Vec<PageGuesses>> {
    for page in pages {
        snapshot.page(*page)?;
    }
    let mut found = Vec::new();
    for page in snapshot.pages() {
        if !pages.is_empty() && !pages.contains(&page.id()) {
            continue;
        }
        let value = page.page()?;
        let regions = add_block::regions(snapshot, page.id())?;
        // Each block's text region, numbered as read_chapter numbers it.
        let mut blocks = Vec::new();
        if let Some(group) = page.text_group()? {
            for layer in group.text_layers()? {
                let region = layer.content()?.source_region()?;
                blocks.push((layer.id(), region.map(|region| region.id())));
            }
        }
        let guesses = koharu_pipeline::layout_order(
            &layout_boxes(&regions),
            value.width as f32,
            value.height as f32,
        )
        .guesses
        .into_iter()
        .map(|lines| {
            lines
                .into_iter()
                .filter_map(|index| {
                    let region = regions[index].entity;
                    let at = blocks
                        .iter()
                        .position(|(_, block)| *block == Some(region))?;
                    Some(GuessBlock {
                        number: at + 1,
                        id: blocks[at].0,
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|blocks| blocks.len() > 1)
        .collect::<Vec<_>>();
        if !guesses.is_empty() {
            found.push(PageGuesses {
                page: page.id(),
                label: value.label,
                guesses,
            });
        }
    }
    Ok(found)
}

/// The boxes Detect's order reads of a page's regions.
pub(crate) fn layout_boxes(regions: &[Found]) -> Vec<LayoutBox<'static>> {
    regions
        .iter()
        .map(|region| LayoutBox {
            label: region.label,
            bbox: add_block::extents(&region.outline).map(|value| value as f32),
            score: region.score,
        })
        .collect()
}
