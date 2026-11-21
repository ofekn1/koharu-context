//! The labels export: a chapter's text and tags as the prototype's labels file
//! (`cfmt.schema.ChapterLabels`, its docs/label-format.md), so the Python harness scores the fork's
//! runs as it scores its own.
//!
//! ```text
//! Series/<series>/labels/<chapter>.json
//! ```
//!
//! A block's ID is its text content entity, where the tags are, which Send's runs use as the block
//! ID. Pages are numbered from 1 in project order and blocks from 1 in layer order, as Send numbers
//! its lines. What Koharu doesn't keep is left out, and the harness's defaults stand in: the raw
//! OCR, furigana, panels, bubbles, the pre-fill's guesses and the traps. None of the measures of a
//! Send run needs them.
//!
//! The pages' images can go with them ([`save_pages`]), numbered as the labels number the pages,
//! so a block's box crops its page: what the OCR drops, such as furigana, is read there.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use koharu_scene::{AssetRole, Geometry, Snapshot};
use serde::Serialize;

use crate::{runs::write_json, series::Move, tags};

pub const LABELS: &str = "labels";
/// The harness's scene file for a chapter, `labels/scenes/<chapter>.json`. The fork never writes
/// it, but a renamed chapter takes it along, so the harness still finds it.
const SCENES: &str = "scenes";

/// `x0, y0, x1, y1` in page pixels.
type Box = [f64; 4];

#[derive(Clone, Debug, Serialize)]
pub struct ChapterLabels {
    pub schema_version: u32,
    pub series: String,
    pub chapter: String,
    pub pages: Vec<PageLabel>,
    pub blocks: Vec<BlockLabel>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PageLabel {
    pub page: u32,
    /// Koharu's page label.
    pub file: String,
    pub koharu_page_id: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlockLabel {
    pub id: String,
    pub page: u32,
    pub order: u32,
    #[serde(rename = "box")]
    pub bounds: Box,
    pub block_type: &'static str,
    pub speaker: Option<String>,
    pub addressee: Vec<String>,
    pub refers_to: Vec<String>,
    pub source: String,
    pub translate: bool,
    pub reviewed: bool,
}

/// The chapter's labels, from the project as it is now. A block not tagged yet exports as its guess.
pub fn export(snapshot: &Snapshot, series: &str, chapter: &str) -> Result<ChapterLabels> {
    let mut pages = Vec::new();
    let mut blocks = Vec::new();
    for (index, page) in tags::chapter(snapshot)?.into_iter().enumerate() {
        let number = index as u32 + 1;
        let size = snapshot.page(page.page)?.page()?;
        pages.push(PageLabel {
            page: number,
            file: page.label,
            koharu_page_id: page.page.to_string(),
            width: size.width.round() as u32,
            height: size.height.round() as u32,
        });
        for (order, block) in page.blocks.into_iter().enumerate() {
            blocks.push(BlockLabel {
                id: block.content.to_string(),
                page: number,
                order: order as u32 + 1,
                bounds: bounds(snapshot, &block)?,
                block_type: block.tags.block_type.name(),
                speaker: block.tags.speaker,
                addressee: block.tags.addressee,
                refers_to: block.tags.refers_to,
                source: block.source,
                translate: block.tags.translate,
                reviewed: block.tags.reviewed,
            });
        }
    }
    Ok(ChapterLabels {
        schema_version: 1,
        series: series.to_owned(),
        chapter: chapter.to_owned(),
        pages,
        blocks,
    })
}

/// Where the text was read from, as the prototype's box was the detection's; else where it's
/// lettered. A block with neither, which Koharu doesn't make, gets an empty box.
fn bounds(snapshot: &Snapshot, block: &tags::Block) -> Result<Box> {
    let region = snapshot.text_content(block.content)?.source_region()?;
    let geometry = match region {
        Some(region) => Some(region.geometry()?),
        None => snapshot.text_layer(block.layer)?.frame()?,
    };
    Ok(geometry.as_ref().map_or([0.0; 4], rectangle))
}

fn rectangle(geometry: &Geometry) -> Box {
    let mut out = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for point in &geometry.points {
        out = [
            out[0].min(point.x),
            out[1].min(point.y),
            out[2].max(point.x),
            out[3].max(point.y),
        ];
    }
    out
}

/// Saves the labels in the series folder, replacing the chapter's last export.
pub fn save(series_dir: &Path, labels: &ChapterLabels) -> Result<PathBuf> {
    let path = path(series_dir, &labels.chapter);
    write_json(&path, labels)?;
    Ok(path)
}

/// Where a chapter's labels are, exported or not.
pub fn path(series_dir: &Path, chapter: &str) -> PathBuf {
    series_dir.join(LABELS).join(format!("{chapter}.json"))
}

/// The chapter's labels and scene file, as a rename from `from` to `to` moves them.
pub fn renames(series_dir: &Path, from: &str, to: &str) -> Vec<Move> {
    let scenes = series_dir.join(LABELS).join(SCENES);
    [
        (path(series_dir, from), path(series_dir, to)),
        (
            scenes.join(format!("{from}.json")),
            scenes.join(format!("{to}.json")),
        ),
    ]
    .into_iter()
    .filter(|(from, _)| from.is_file())
    .map(|(from, to)| Move {
        from,
        to,
        names_chapter: true,
    })
    .collect()
}

/// Writes each page's image, as imported, to `dir` as `p001.jpg`, `p002.jpg`, …: the labels'
/// page numbers, in the labels' page order. The boxes are in these images' pixels.
pub async fn save_pages(snapshot: &Snapshot, dir: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let source = AssetRole::new("source")?;
    let mut written = Vec::new();
    for (index, page) in snapshot.pages().enumerate() {
        let number = index + 1;
        let asset = snapshot
            .asset(page.id(), &source)?
            .with_context(|| format!("page {number} has no image"))?;
        let extension = image::ImageFormat::from_mime_type(&asset.media_type)
            .and_then(|format| format.extensions_str().first())
            .with_context(|| format!("page {number}'s image is {:?}", asset.media_type))?;
        let path = dir.join(format!("p{number:03}.{extension}"));
        std::fs::write(&path, snapshot.read_blob(asset.blob).await?)
            .with_context(|| format!("failed to write {}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use koharu_scene::{
        AssetInput, AssetMetadata, At, Authored, Origin, PageDraft, Session, SourceText,
        TextLayout, TextLayoutKind, TextRole,
    };

    use super::*;
    use crate::tags::{BlockType, TagEdit};

    /// Two pages: the first with a dialogue block lettered in a frame and an untagged block with no
    /// geometry, the second with one block. Returns the layers.
    async fn chapter(session: &mut Session) -> Vec<koharu_scene::EntityId> {
        let mut layers = Vec::new();
        let patch = session
            .snapshot()
            .patch(|edit| {
                for (label, count) in [("001", 2), ("002", 1)] {
                    let page = edit.add_page(PageDraft::new(label, 800.4, 1199.6), At::End)?;
                    for index in 0..count {
                        let content = edit.add_text_content(page, At::End)?;
                        edit.set(
                            content,
                            &SourceText {
                                text: Authored::user(format!("{label} line {index}")),
                                language: None,
                            },
                        )?;
                        edit.set(
                            content,
                            &TextRole {
                                origin: Origin::User,
                                role: "dev.koharu.text.dialogue".to_owned(),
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
                        if index == 0 {
                            edit.set(layer, &Geometry::rectangle(10.0, 20.0, 30.0, 40.0))?;
                        }
                        layers.push(layer);
                    }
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

    #[tokio::test]
    async fn exports_the_blocks_as_send_numbers_them() {
        let mut session = Session::memory().await.unwrap();
        let layers = chapter(&mut session).await;
        let patch = tags::edit(
            &session.snapshot(),
            &layers[..1],
            &[
                TagEdit::BlockType(BlockType::Thought),
                TagEdit::Speaker(Some("tomo".into())),
                TagEdit::RefersTo {
                    character: "lily".into(),
                    on: true,
                },
                TagEdit::Reviewed(true),
            ],
        )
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
        let labels = export(&snapshot, "example", "ch03").unwrap();
        let sent = crate::send::blocks(&snapshot).unwrap();
        assert_eq!(
            labels
                .blocks
                .iter()
                .map(|b| b.id.clone())
                .collect::<Vec<_>>(),
            sent.iter()
                .map(|b| b.content.to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            labels.blocks.iter().map(|b| b.page).collect::<Vec<_>>(),
            sent.iter().map(|b| b.page).collect::<Vec<_>>()
        );
        assert_eq!(
            labels
                .blocks
                .iter()
                .map(|b| (b.page, b.order))
                .collect::<Vec<_>>(),
            [(1, 1), (1, 2), (2, 1)]
        );
        assert_eq!(labels.pages[0].file, "001");
        assert_eq!((labels.pages[0].width, labels.pages[0].height), (800, 1200));

        let tagged = &labels.blocks[0];
        assert_eq!(tagged.block_type, "thought");
        assert_eq!(tagged.speaker.as_deref(), Some("tomo"));
        assert_eq!(tagged.refers_to, ["lily"]);
        assert!(tagged.reviewed && tagged.translate);
        assert_eq!(tagged.bounds, [10.0, 20.0, 40.0, 60.0]);

        let guessed = &labels.blocks[1];
        assert_eq!(guessed.block_type, "dialogue");
        assert!(!guessed.reviewed);
        assert_eq!(guessed.bounds, [0.0; 4]);
    }

    #[tokio::test]
    async fn saves_in_the_series_labels_folder_in_the_harness_format() {
        let mut session = Session::memory().await.unwrap();
        chapter(&mut session).await;
        let labels = export(&session.snapshot(), "example", "ch03").unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = save(folder.path(), &labels).unwrap();
        assert_eq!(path, folder.path().join("labels").join("ch03.json"));
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(json["schema_version"], 1);
        let block = &json["blocks"][0];
        assert_eq!(block["box"], serde_json::json!([10.0, 20.0, 40.0, 60.0]));
        assert_eq!(block["speaker"], serde_json::Value::Null);
        assert_eq!(block["addressee"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn saves_each_page_image_under_its_labels_page_number() {
        let mut session = Session::memory().await.unwrap();
        let source = AssetRole::new("source").unwrap();
        let patch = session
            .snapshot()
            .patch(|edit| {
                for (label, media_type, bytes) in [
                    ("b.jpg", "image/jpeg", b"jpeg".as_slice()),
                    ("a.png", "image/png", b"png".as_slice()),
                ] {
                    let page = edit.add_page(PageDraft::new(label, 10.0, 20.0), At::End)?;
                    edit.set_asset(
                        page,
                        &source,
                        AssetInput::new(
                            bytes.to_vec(),
                            media_type,
                            AssetMetadata {
                                width: Some(10),
                                height: Some(20),
                                attributes: Default::default(),
                            },
                        ),
                    )?;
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

        let snapshot = session.snapshot();
        let folder = tempfile::tempdir().unwrap();
        let written = save_pages(&snapshot, folder.path()).await.unwrap();
        assert_eq!(
            written,
            [
                folder.path().join("p001.jpg"),
                folder.path().join("p002.png")
            ],
            "numbered in page order, not by name"
        );
        assert_eq!(std::fs::read(&written[0]).unwrap(), b"jpeg");
        let labels = export(&snapshot, "example", "ch03").unwrap();
        assert_eq!(
            labels
                .pages
                .iter()
                .map(|page| (page.page, page.file.as_str()))
                .collect::<Vec<_>>(),
            [(1, "b.jpg"), (2, "a.png")]
        );
    }
}
