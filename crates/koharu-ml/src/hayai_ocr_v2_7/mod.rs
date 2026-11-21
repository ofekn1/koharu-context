//! Hayai OCR v2.7 Supernova: crop-level OCR for Japanese, Chinese, Korean,
//! and English text. A SigLIP2 NaFlex encoder's 2x2 patch blocks are merged
//! into one token each by a projector that also reads them in both writing
//! directions, then a small GQA transformer decoder reads them over a shared
//! visual and textual prefix, with every encoder depth fused into its visual
//! tokens, block-causal attention, and 2D multimodal RoPE.
//!
//! Upstream:
//! https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova/tree/5289b2cfdfd375dd651611b27ea87d21b5877008
//!
//! Fork: upstream replaced Hayai v2 with this; the fork keeps both, so this is its own module
//! beside `hayai_ocr`, ported from koharu-rs/koharu `b9ac3c94`. Upstream decodes a page's crops
//! together; the fork's OCR stage reads one crop at a time, so `inference` takes one.

mod config;
mod model;
mod processor;

use anyhow::{Context, Result, ensure};
use image::DynamicImage;
use koharu_torch::Device;

use crate::backend::TryIntoDevice;

use self::{
    config::HayaiConfig,
    model::Model,
    processor::{ImageProcessor, Tokenizer},
};

crate::model_repository!("JustANormalTinkerer/hayai-ocr-v2.7-supernova" @ "5289b2cfdfd375dd651611b27ea87d21b5877008" {
    CONFIG = "config.json",
    WEIGHTS = "model.safetensors",
    TOKENIZER = "tokenizer.json",
});

#[derive(Debug)]
pub struct HayaiOcrV2_7 {
    model: Model,
    processor: ImageProcessor,
    tokenizer: Tokenizer,
    device: Device,
}

impl HayaiOcrV2_7 {
    pub async fn load(device: crate::Device) -> Result<Self> {
        let device: Device = device.try_into_device()?;
        let (config_path, weights_path, tokenizer_path) = tokio::try_join!(
            async {
                CONFIG
                    .resolve()
                    .await
                    .context("failed to resolve Hayai OCR v2.7 config")
            },
            async {
                WEIGHTS
                    .resolve()
                    .await
                    .context("failed to resolve Hayai OCR v2.7 weights")
            },
            async {
                TOKENIZER
                    .resolve()
                    .await
                    .context("failed to resolve Hayai OCR v2.7 tokenizer")
            },
        )?;

        let config = HayaiConfig::from_file(&config_path)
            .with_context(|| format!("failed to read {}", config_path.display()))?;
        let tokenizer = Tokenizer::from_file(&tokenizer_path)?;
        ensure!(
            tokenizer.len() == config.vocab_size as usize,
            "Hayai OCR vocabulary has {} entries but the decoder has {} outputs",
            tokenizer.len(),
            config.vocab_size
        );

        let mut model = Model::new(&config, &tokenizer, device)?;
        model
            .load(&weights_path)
            .with_context(|| format!("failed to load {}", weights_path.display()))?;

        Ok(Self {
            model,
            processor: ImageProcessor::new(device),
            tokenizer,
            device,
        })
    }

    pub fn inference(&self, image: &DynamicImage) -> Result<String> {
        koharu_torch::no_grad(|| {
            let input = self.processor.preprocess(image)?;
            let token_ids = self
                .model
                .generate(&[input], &self.tokenizer, self.device)?;
            self.tokenizer.decode(&token_ids[0])
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::HayaiOcrV2_7;

    #[tokio::test]
    #[ignore = "downloads the checkpoint and requires the LibTorch runtime"]
    async fn checkpoint_matches_upstream_character_sequence() -> anyhow::Result<()> {
        crate::init().await?;
        let model = HayaiOcrV2_7::load(crate::Device::cpu()).await?;
        let input =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("benches/fixtures/ocr/title.png");
        let text = model.inference(&image::open(input)?)?;
        // Verified against the pinned upstream `HayaiModel.ocr` with
        // `max_patches="auto"` on the identical fixture crop.
        assert_eq!(text, "対策委員会です!");
        Ok(())
    }
}
