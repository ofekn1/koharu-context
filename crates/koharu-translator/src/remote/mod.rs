mod caiyun;
mod claude;
mod deepl;
mod deepseek;
mod gemini;
mod google_cloud;
mod grok;
mod lm_studio;
mod minimax;
mod openai;
mod openai_compatible;
mod openrouter;

use anyhow::Context;
use futures::{FutureExt, future::BoxFuture, future::join_all};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};

pub use caiyun::CaiyunConfig;
pub use claude::ClaudeConfig;
pub use deepl::DeepLConfig;
pub use deepseek::DeepSeekConfig;
pub use gemini::GeminiConfig;
pub use google_cloud::GoogleCloudConfig;
pub use grok::GrokConfig;
pub use lm_studio::LmStudioConfig;
pub use minimax::MiniMaxConfig;
pub use openai::OpenAiConfig;
pub use openai_compatible::OpenAiCompatibleConfig;
pub use openrouter::OpenRouterConfig;

use crate::{
    Error, GenerationConfig, Model, ModelSelection, Provider, ProvidersConfig, Result,
    TranslationRequest,
};

pub(crate) async fn translate(
    client: &Client,
    providers: &ProvidersConfig,
    selection: &ModelSelection,
    generation: &GenerationConfig,
    request: &TranslationRequest,
) -> Result<Vec<String>> {
    let model = || {
        selection
            .model
            .as_deref()
            .with_context(|| format!("{} requires a selected model", selection.provider))
    };
    match selection.provider {
        Provider::OpenAi => {
            openai::translate(client, &providers.openai, model()?, generation, request).await
        }
        Provider::Gemini => {
            gemini::translate(client, &providers.gemini, model()?, generation, request).await
        }
        Provider::Claude => {
            claude::translate(client, &providers.claude, model()?, generation, request).await
        }
        Provider::Grok => {
            grok::translate(client, &providers.grok, model()?, generation, request).await
        }
        Provider::MiniMax => {
            minimax::translate(client, &providers.minimax, model()?, generation, request).await
        }
        Provider::DeepSeek => {
            deepseek::translate(client, &providers.deepseek, model()?, generation, request).await
        }
        Provider::OpenAiCompatible => {
            openai_compatible::translate(
                client,
                &providers.openai_compatible,
                model()?,
                generation,
                request,
            )
            .await
        }
        Provider::OpenRouter => {
            openrouter::translate(client, &providers.openrouter, model()?, generation, request)
                .await
        }
        Provider::LmStudio => {
            lm_studio::translate(client, &providers.lm_studio, model()?, generation, request).await
        }
        Provider::DeepL => deepl::translate(client, &providers.deepl, request).await,
        Provider::GoogleCloudTranslation => {
            google_cloud::translate(client, &providers.google_cloud_translation, request).await
        }
        Provider::Caiyun => caiyun::translate(client, &providers.caiyun, request).await,
        Provider::Local => unreachable!("local translation has its own backend"),
    }
}

/// Every provider's models, and the providers whose list didn't load, each with its reason.
pub(crate) async fn models(
    client: &Client,
    providers: &ProvidersConfig,
) -> (Vec<Model>, Vec<ListFailure>) {
    let pending: Vec<(Provider, BoxFuture<'_, Result<Vec<Model>>>)> = vec![
        (Provider::OpenAi, openai::models(client).boxed()),
        (Provider::Gemini, gemini::models(client).boxed()),
        (Provider::Claude, claude::models(client).boxed()),
        (Provider::Grok, grok::models(client).boxed()),
        (Provider::MiniMax, minimax::models(client).boxed()),
        (Provider::DeepSeek, deepseek::models(client).boxed()),
        (
            Provider::OpenAiCompatible,
            openai_compatible::models(client, &providers.openai_compatible).boxed(),
        ),
        (Provider::OpenRouter, openrouter::models(client).boxed()),
        (
            Provider::LmStudio,
            lm_studio::models(client, &providers.lm_studio).boxed(),
        ),
        (Provider::DeepL, deepl::models().boxed()),
        (
            Provider::GoogleCloudTranslation,
            google_cloud::models().boxed(),
        ),
        (Provider::Caiyun, caiyun::models().boxed()),
    ];
    let (listing, pending): (Vec<_>, Vec<_>) = pending.into_iter().unzip();
    let mut models = Vec::new();
    let mut failed = Vec::new();
    for (provider, result) in listing.into_iter().zip(join_all(pending).await) {
        match result {
            Ok(mut provider_models) => models.append(&mut provider_models),
            Err(error) => {
                // Fork: `{:#}` keeps the whole cause chain, so a decode failure names the field
                // that broke, in the log and in Choose models.
                let error = format!("{error:#}");
                tracing::warn!(%provider, %error, "failed to list translation models");
                failed.push(ListFailure { provider, error });
            }
        }
    }
    models.sort_by(|left, right| {
        left.provider
            .to_string()
            .cmp(&right.provider.to_string())
            .then_with(|| left.model.cmp(&right.model))
    });
    models.dedup_by(|left, right| left.provider == right.provider && left.model == right.model);
    (models, failed)
}

/// A provider whose model list didn't load: its request failed, or its answer didn't decode.
#[derive(Clone, Debug)]
pub struct ListFailure {
    pub provider: Provider,
    pub error: String,
}

/// Reads a provider's model list entry by entry, skipping an entry that doesn't decode so one
/// odd model can't hide the rest. Fork: the same leniency as upstream since 0.84, whose model
/// listing (rig-core 0.47.1, `providers/gemini/model_listing.rs`) takes each model's ID and reads
/// its other fields only when they are there; each provider's listed model keeps only the ID
/// required for the same reason.
pub(super) fn readable_entries<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let entries = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| match serde_json::from_value(entry) {
            Ok(model) => Some(model),
            Err(error) => {
                tracing::warn!(%error, "skipped a model list entry that doesn't decode");
                None
            }
        })
        .collect())
}

pub(super) async fn send_json<T: DeserializeOwned>(
    provider: &'static str,
    request: RequestBuilder,
) -> Result<T> {
    let response = request
        .send()
        .await
        .with_context(|| format!("{provider} request failed"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .with_context(|| format!("failed to read {provider} response"))?;

    if !status.is_success() {
        let lower = text.to_ascii_lowercase();
        if status == StatusCode::TOO_MANY_REQUESTS
            || lower.contains("insufficient_quota")
            || lower.contains("resource_exhausted")
            || lower.contains("rate limit exceeded")
            || lower.contains("credit balance is too low")
        {
            return Err(Error::QuotaExceeded { provider });
        }
        return Err(Error::Api {
            provider,
            status: status.as_u16(),
            message: text.chars().take(4096).collect(),
        });
    }

    serde_json::from_str(&text)
        .with_context(|| format!("failed to decode {provider} response"))
        .map_err(Into::into)
}
