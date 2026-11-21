//! manga-ocr-ar-experimental: crop-level OCR for Japanese manga. A 12-layer
//! MonkeyOCRv2-B vision tower's states at every depth are fused into one
//! memory, which a single-block autoregressive decoder reads, its output
//! weights tied to the token embedding. The checkpoint is licensed
//! CC BY-NC-SA 4.0.
//!
//! Upstream:
//! https://huggingface.co/muscgab/manga-ocr-ar-experimental/tree/7873d8492307a021d6087b2c2b5f576a30b4acae
//!
//! Fork: upstream replaced Manga OCR with this; the fork keeps every engine, so this is one more
//! beside them, ported from koharu-rs/koharu `95e54810`. Upstream decodes a page's crops in
//! batches of 64; the fork's OCR stage reads one crop at a time, so `inference` takes one. Each
//! crop is padded to the patch budget and masked either way, so a crop reads the same alone.

mod config;
mod model;
mod processor;

use anyhow::{Context, Result};
use image::DynamicImage;
use koharu_torch::Device;

use crate::backend::TryIntoDevice;

use self::{
    config::Config,
    model::Model,
    processor::{Vocabulary, preprocess},
};

crate::model_repository!("muscgab/manga-ocr-ar-experimental" @ "7873d8492307a021d6087b2c2b5f576a30b4acae" {
    CONFIG = "config.json",
    WEIGHTS = "model.safetensors",
    VOCABULARY = "vocab.json",
});

#[derive(Debug)]
pub struct MangaOcrAr {
    model: Model,
    patch_budget: i64,
    vocabulary: Vocabulary,
}

impl MangaOcrAr {
    pub async fn load(device: crate::Device) -> Result<Self> {
        let device: Device = device.try_into_device()?;
        let (config_path, weights_path, vocabulary_path) = tokio::try_join!(
            async {
                CONFIG
                    .resolve()
                    .await
                    .context("failed to resolve manga-ocr-ar config")
            },
            async {
                WEIGHTS
                    .resolve()
                    .await
                    .context("failed to resolve manga-ocr-ar weights")
            },
            async {
                VOCABULARY
                    .resolve()
                    .await
                    .context("failed to resolve manga-ocr-ar vocabulary")
            },
        )?;
        let read = |path: &std::path::Path| {
            std::fs::read(path).with_context(|| format!("failed to read {}", path.display()))
        };
        let config: Config = serde_json::from_slice(&read(&config_path)?)?;
        let vocabulary: Vocabulary = serde_json::from_slice(&read(&vocabulary_path)?)?;

        let mut model = Model::new(&config, vocabulary.len(), device);
        model
            .load(&weights_path)
            .with_context(|| format!("failed to load {}", weights_path.display()))?;
        Ok(Self {
            model,
            patch_budget: config.patch_budget,
            vocabulary,
        })
    }

    /// The text of one crop.
    pub fn inference(&self, image: &DynamicImage) -> Result<String> {
        koharu_torch::no_grad(|| {
            let crop = preprocess(image, self.patch_budget)?;
            let token_ids = self.model.generate(&[crop])?;
            Ok(self.vocabulary.decode(&token_ids[0]))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::MangaOcrAr;

    #[tokio::test]
    #[ignore = "downloads the checkpoint and requires the LibTorch runtime"]
    async fn checkpoint_matches_upstream_text() -> anyhow::Result<()> {
        crate::init().await?;
        let model = MangaOcrAr::load(crate::Device::cpu()).await?;
        let input =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("benches/fixtures/ocr/title.png");
        let text = model.inference(&image::open(input)?)?;
        // Verified against the pinned upstream `MangaOCR` on the identical
        // fixture crop.
        assert_eq!(text, "対策委員会です!");
        Ok(())
    }
}
