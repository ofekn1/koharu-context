//! A second OCR engine's reading of the open chapter's lines: the MCP
//! server's `read_with` and `unload_engine`, and the window's Read again with another OCR engine
//! when it comes. The pipeline holds one OCR engine, its OCR stage's (`PipelineConfig.ocr`); this
//! holds one more, loaded on first use and kept until unloaded, outside the stages' memory
//! accounting. On an 8 GB GPU both fit only while nothing else big is loaded, so the agent is told
//! to unload it when done.
//!
//! A reading is never written to the chapter. It's kept here, by block, with the box it read and
//! the Japanese it was compared with, so `find_suspect_lines` can compare it with the block's
//! Japanese; a block whose box or Japanese has changed since drops its readings, since the
//! doubt they raised was about another text. A reading the agent settled stays, as settled.

use std::collections::HashMap;

use anyhow::{Context as _, Result, bail};
use cfmt::{agent, suspect::Reading};
use image::DynamicImage;
use koharu_pipeline::{OcrModel, OcrReader};
use koharu_scene::{AssetRole, EntityId, Geometry, Origin, Snapshot};

/// One reading, as kept.
struct Held {
    engine: OcrModel,
    text: String,
    /// The block's box when it was read.
    area: [f64; 4],
    /// The block's Japanese when it was read.
    japanese: String,
    /// The agent looked and kept the block's Japanese (`settle_readings`).
    settled: bool,
}

/// The second engine and its readings, managed by the app.
#[derive(Default)]
pub(crate) struct SecondReading {
    engine: tokio::sync::Mutex<Option<OcrReader>>,
    readings: parking_lot::Mutex<HashMap<EntityId, Vec<Held>>>,
}

/// The engine's name, as the pipeline's settings spell it.
pub(crate) fn name(model: &OcrModel) -> &'static str {
    match model {
        OcrModel::PaddleOcrVl1_6 => "paddleocr-vl-1.6",
        OcrModel::MangaOcr => "manga-ocr",
        OcrModel::BaberuOcr => "baberu-ocr",
        OcrModel::HayaiOcr => "hayai-ocr",
        OcrModel::HayaiOcrV2_7 => "hayai-ocr-v2.7",
        OcrModel::MangaOcrAr => "manga-ocr-ar",
    }
}

impl SecondReading {
    /// Reads `layers` with `engine`, loading it first, or swapping it for the engine held. Each
    /// block is read as the OCR stage reads it: its Detect region cropped from the page's art, or
    /// its own box for a block the user drew. Stops between blocks once `stopped` says so, keeping
    /// what it read.
    pub(crate) async fn read(
        &self,
        snapshot: &Snapshot,
        engine: OcrModel,
        layers: &[EntityId],
        stopped: impl Fn() -> bool,
    ) -> Result<Vec<(EntityId, String)>> {
        if layers.is_empty() {
            bail!("no lines to read");
        }
        let mut by_page = Vec::<(EntityId, Vec<(EntityId, Geometry, [f64; 4], String)>)>::new();
        for layer in layers {
            let (page, geometry, area) = region(snapshot, *layer)?;
            let block = (*layer, geometry, area, japanese(snapshot, *layer)?);
            match by_page.iter_mut().find(|(listed, _)| *listed == page) {
                Some((_, blocks)) => blocks.push(block),
                None => by_page.push((page, vec![block])),
            }
        }

        let mut held = self.engine.lock().await;
        if held
            .as_ref()
            .is_some_and(|reader| *reader.model() != engine)
        {
            // The engine held goes before the next loads, so the two are never both in memory.
            held.take();
        }
        if held.is_none() {
            *held = Some(OcrReader::load(engine.clone(), koharu_ml::device(false)).await?);
        }
        let reader = held.as_ref().expect("the engine was just loaded");

        let mut read = Vec::with_capacity(layers.len());
        'pages: for (page, blocks) in by_page {
            let art = source(snapshot, page).await?;
            for (layer, geometry, area, japanese) in blocks {
                if stopped() {
                    break 'pages;
                }
                let text = reader
                    .read(&art, std::slice::from_ref(&geometry))
                    .await?
                    .pop()
                    .unwrap_or_default();
                let mut readings = self.readings.lock();
                let kept = readings.entry(layer).or_default();
                kept.retain(|reading| reading.engine != engine);
                kept.push(Held {
                    engine: engine.clone(),
                    text: text.clone(),
                    area,
                    japanese,
                    settled: false,
                });
                read.push((layer, text));
            }
        }
        Ok(read)
    }

    /// Frees the engine's memory. None when none was loaded. Its readings are kept.
    pub(crate) async fn unload(&self) -> Option<OcrModel> {
        let unloaded = self
            .engine
            .lock()
            .await
            .take()
            .map(|reader| reader.model().clone());
        // The dropped engine's memory stays in libtorch's cache, which the GPU counts as used.
        if unloaded.is_some() {
            koharu_ml::torch::Cuda::empty_cache();
        }
        unloaded
    }

    /// The engine loaded now, if any.
    pub(crate) async fn loaded(&self) -> Option<OcrModel> {
        self.engine
            .lock()
            .await
            .as_ref()
            .map(|reader| reader.model().clone())
    }

    /// Settles the readings of `layers`: the agent looked and their Japanese is right. Answers
    /// with the blocks that had a reading to settle.
    pub(crate) fn settle(&self, snapshot: &Snapshot, layers: &[EntityId]) -> Vec<EntityId> {
        self.drop_stale(snapshot);
        let mut readings = self.readings.lock();
        layers
            .iter()
            .filter(|layer| {
                readings.get_mut(layer).is_some_and(|held| {
                    held.iter_mut().for_each(|reading| reading.settled = true);
                    true
                })
            })
            .copied()
            .collect()
    }

    /// Drops the readings of blocks whose box or Japanese isn't what was read.
    fn drop_stale(&self, snapshot: &Snapshot) {
        self.readings.lock().retain(|layer, held| {
            let area = agent::block_box(snapshot, *layer).ok().flatten();
            let now = japanese(snapshot, *layer).ok();
            held.retain(|reading| {
                area == Some(reading.area) && now.as_deref() == Some(reading.japanese.as_str())
            });
            !held.is_empty()
        });
    }

    /// The readings of `snapshot`'s blocks whose box and Japanese are the ones read.
    pub(crate) fn readings(&self, snapshot: &Snapshot) -> HashMap<EntityId, Vec<Reading>> {
        self.drop_stale(snapshot);
        let readings = self.readings.lock();
        readings
            .iter()
            .map(|(layer, held)| {
                (
                    *layer,
                    held.iter()
                        .map(|reading| Reading {
                            engine: name(&reading.engine).to_owned(),
                            text: reading.text.clone(),
                            settled: reading.settled,
                        })
                        .collect(),
                )
            })
            .collect()
    }
}

/// A block's Japanese, empty when OCR hasn't read it.
fn japanese(snapshot: &Snapshot, layer: EntityId) -> Result<String> {
    Ok(snapshot
        .text_layer(layer)?
        .content()?
        .source()?
        .map(|source| source.text.value)
        .unwrap_or_default())
}

/// The OCR engine that wrote a block's Japanese, by name, as the OCR stage records it: none once
/// the user or an agent wrote it. A second reading by that same engine would only agree with it.
pub(crate) fn read_by(snapshot: &Snapshot, layer: EntityId) -> Result<Option<String>> {
    Ok(snapshot
        .text_layer(layer)?
        .content()?
        .source()?
        .and_then(|source| {
            let ocr = agent::writer(&source.text.origin) == "ocr";
            match source.text.origin {
                Origin::Generated(generation) if ocr => generation.model,
                _ => None,
            }
        }))
}

/// A block's page, the region OCR reads, and its box: its Detect region, or its own geometry for a
/// block the user drew, as `agent::block_box` takes them.
fn region(snapshot: &Snapshot, layer: EntityId) -> Result<(EntityId, Geometry, [f64; 4])> {
    let content = snapshot
        .text_layer(layer)
        .with_context(|| format!("{layer} isn't a text block"))?
        .content()?;
    let geometry = match content.source_region()? {
        Some(region) => Some(region.geometry()?),
        None => snapshot.component::<Geometry>(layer)?,
    }
    .with_context(|| format!("block {layer} has no box to read"))?;
    let area = agent::block_box(snapshot, layer)?
        .with_context(|| format!("block {layer} has no box to read"))?;
    let page = snapshot
        .pages()
        .find(|page| {
            page.text_group()
                .ok()
                .flatten()
                .and_then(|group| group.text_layers().ok())
                .is_some_and(|mut layers| layers.any(|text| text.id() == layer))
        })
        .with_context(|| format!("no text block {layer} in the open chapter"))?
        .id();
    Ok((page, geometry, area))
}

/// A page's source art, decoded.
pub(crate) async fn source(snapshot: &Snapshot, page: EntityId) -> Result<DynamicImage> {
    let blob = snapshot
        .asset(page, &AssetRole::new("source")?)?
        .with_context(|| format!("page {page} has no source image"))?
        .blob;
    let bytes = snapshot.read_blob(blob).await?;
    tokio_rayon::spawn(move || {
        image::load_from_memory(&bytes).context("failed to decode the page's art")
    })
    .await
}
