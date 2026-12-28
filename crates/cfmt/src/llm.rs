//! OpenRouter calls with a per-run spending cap, ported from the prototype's `cfmt.llm`.
//!
//! The key is Koharu's own OpenRouter key, from the Windows credential store. The caller hands it
//! in, it's sent only to OpenRouter, and it isn't logged or put in an error message.
//!
//! Before each call, the client estimates its cost and refuses it if the run would go over its cap
//! (default $1). The model list and the key's spend are free: they call no model.
//!
//! A model on this PC goes to [`LocalServer`] instead, through upstream Koharu's local providers,
//! and one on another provider's key upstream keeps (Gemini, OpenAI, Claude, Grok, DeepSeek,
//! MiniMax) to [`Hosted`].

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow, bail};
use serde::Serialize;
use serde_json::{Value, json};
use specta::Type;

use crate::{
    contract::{Chat, ChatRequest, ChatResult, Message, ReplyFormat},
    runs::CallLog,
    send::{OFF, Source},
};

pub const API: &str = "https://openrouter.ai/api/v1";
pub const DEFAULT_MAX_COST_USD: f64 = 1.0;
/// The app's name in OpenRouter's activity, where its calls are listed.
const APP_TITLE: &str = "Koharu Context";
/// Retrying can't fix these.
const FATAL_STATUS: [u16; 5] = [400, 401, 402, 403, 404];

/// The run would go over its cap. Retrying can't fix it, and a run stopped by it keeps its log.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct BudgetExceeded(pub String);

/// A rough count, erring high: about 1.2 tokens per Japanese character and 1 per 3.5 others.
pub fn estimate_tokens(text: &str) -> u64 {
    let (cjk, all) = text.chars().fold((0u64, 0u64), |(cjk, all), character| {
        (cjk + u64::from(character as u32 >= 0x3000), all + 1)
    });
    (cjk as f64 * 1.2 + (all - cjk) as f64 / 3.5) as u64 + 1
}

/// A rough count for a page's image at [`crate::contract::PAGE_IMAGE_SIDE`], erring high, as the
/// text's does. Each provider counts its own way: Anthropic about 1,550 for a page that tall (its
/// width times height over 750, once it scales it to 1.15 megapixels), OpenAI's high detail about
/// 1,100 in tiles and Gemini about as many.
pub const PAGE_IMAGE_TOKENS: u64 = 1_600;

pub fn estimate_message_tokens(messages: &[Message]) -> u64 {
    messages
        .iter()
        .map(|message| {
            estimate_tokens(&message.content) + 4 + PAGE_IMAGE_TOKENS * message.images.len() as u64
        })
        .sum()
}

/// How a client's API takes a message with images. One with none goes as `{role, content}`, as it
/// always has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wire {
    /// OpenAI-style chat completions: OpenRouter's, the servers on this PC and most hosted APIs.
    Chat,
    /// Anthropic's Messages API.
    Messages,
    /// xAI's Responses API.
    Responses,
}

impl Wire {
    /// `messages` as the API takes them: the text first, then each image, as upstream's providers
    /// attach a page.
    fn messages<'a>(self, messages: impl IntoIterator<Item = &'a Message>) -> Value {
        messages
            .into_iter()
            .map(|message| {
                if message.images.is_empty() {
                    return json!({"role": message.role, "content": message.content});
                }
                let (text, images) = match self {
                    Wire::Chat => (
                        json!({"type": "text", "text": message.content}),
                        message
                            .images
                            .iter()
                            .map(|image| {
                                json!({"type": "image_url", "image_url": {"url": image.data_url()}})
                            })
                            .collect::<Vec<_>>(),
                    ),
                    Wire::Messages => (
                        json!({"type": "text", "text": message.content}),
                        message
                            .images
                            .iter()
                            .map(|image| {
                                json!({"type": "image", "source": {
                                    "type": "base64", "media_type": "image/jpeg", "data": image.base64,
                                }})
                            })
                            .collect(),
                    ),
                    Wire::Responses => (
                        json!({"type": "input_text", "text": message.content}),
                        message
                            .images
                            .iter()
                            .map(|image| json!({"type": "input_image", "image_url": image.data_url()}))
                            .collect(),
                    ),
                };
                let parts = std::iter::once(text).chain(images).collect::<Vec<_>>();
                json!({"role": message.role, "content": parts})
            })
            .collect()
    }
}

/// Whether a model reads images, and if not, why, or why it isn't known: shown under Ask's page
/// switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct ReadsImages {
    pub reads: bool,
    pub reason: Option<String>,
}

impl ReadsImages {
    pub const YES: Self = Self {
        reads: true,
        reason: None,
    };

    pub fn no(reason: impl Into<String>) -> Self {
        Self {
            reads: false,
            reason: Some(reason.into()),
        }
    }
}

/// A model's list prices and limits, from OpenRouter's public model list.
#[derive(Clone, Debug)]
pub struct ModelInfo {
    pub model: String,
    pub input_per_token: f64,
    pub output_per_token: f64,
    pub max_output_tokens: Option<u64>,
    /// Request parameters some provider accepts; None if unlisted.
    pub parameters: Option<BTreeSet<String>>,
    /// OpenRouter names its Hugging Face weights.
    pub open_weights: bool,
    /// Whether reasoning can be turned off: OpenRouter lists `none` among the model's
    /// efforts. A model whose reasoning is mandatory rejects `none`.
    pub turns_off: bool,
    /// The kinds of input OpenRouter lists for it (`text`, `image`, `file`…); None if unlisted,
    /// and for a model on this PC, whose server says ([`LocalServer::reads_images`]).
    pub input_modalities: Option<BTreeSet<String>>,
    /// Why a hosted API's model has no price: OpenRouter's list lacks it or didn't load. Its prices
    /// read as 0, so nothing can estimate it or hold it to a cap, and the warning says so. None for
    /// a priced model and for one on this PC, which is free.
    pub unpriced: Option<String>,
}

impl ModelInfo {
    /// A model as OpenRouter's public list has it; None for one without prices.
    fn from_openrouter(listed: &Value) -> Option<Self> {
        let price = |name: &str| listed["pricing"][name].as_str()?.parse::<f64>().ok();
        let (Some(id), Some(input), Some(output)) =
            (listed["id"].as_str(), price("prompt"), price("completion"))
        else {
            return None;
        };
        let parameters = listed["supported_parameters"].as_array().map(|parameters| {
            parameters
                .iter()
                .filter_map(|parameter| Some(parameter.as_str()?.to_owned()))
                .collect()
        });
        Some(Self {
            model: id.to_owned(),
            input_per_token: input,
            output_per_token: output,
            max_output_tokens: listed["top_provider"]["max_completion_tokens"].as_u64(),
            parameters,
            open_weights: listed["hugging_face_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty()),
            turns_off: listed["reasoning"]["supported_efforts"]
                .as_array()
                .is_some_and(|efforts| efforts.iter().any(|effort| effort == OFF)),
            input_modalities: listed["architecture"]["input_modalities"]
                .as_array()
                .map(|kinds| {
                    kinds
                        .iter()
                        .filter_map(|kind| Some(kind.as_str()?.to_owned()))
                        .collect()
                }),
            unpriced: None,
        })
    }

    /// Whether it reads images, as OpenRouter lists it: for OpenRouter's models and the hosted
    /// APIs' alike, which are priced by the same list.
    pub fn reads_images(&self) -> ReadsImages {
        match &self.input_modalities {
            Some(kinds) if kinds.contains("image") => ReadsImages::YES,
            Some(_) => ReadsImages::no("OpenRouter lists only text input for this model."),
            None => ReadsImages::no(
                "OpenRouter doesn't list this model's input, so it isn't known whether it reads images.",
            ),
        }
    }

    pub fn accepts(&self, parameter: &str) -> bool {
        self.parameters
            .as_ref()
            .is_none_or(|parameters| parameters.contains(parameter))
    }

    /// Output tokens to budget for a reply, with room for reasoning on models that can reason: some
    /// do it unasked. Sonnet 5.5 spent up to 1.3x the reply on it in the prototype's baselines.
    /// None with reasoning turned off.
    pub fn with_reasoning(&self, reply_tokens: u64, effort: Option<&str>) -> u64 {
        if self.accepts("reasoning") && effort != Some(OFF) {
            2 * reply_tokens
        } else {
            reply_tokens
        }
    }

    pub fn cost(&self, input_tokens: u64, output_tokens: u64) -> f64 {
        input_tokens as f64 * self.input_per_token + output_tokens as f64 * self.output_per_token
    }
}

/// What a run should cost before retries, from token estimates and OpenRouter's list prices.
/// Output tokens include room for reasoning.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
pub struct Estimate {
    #[specta(type = f64)]
    pub calls: u64,
    #[specta(type = f64)]
    pub input_tokens: u64,
    #[specta(type = f64)]
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub models: BTreeSet<String>,
    /// How `input_tokens` was scaled from the series' past runs on the model; None when it has none.
    pub correction: Option<InputCorrection>,
    /// Why `cost_usd` isn't known and the cap can't hold the run ([`ModelInfo::unpriced`]).
    pub unpriced: Option<String>,
}

/// The input count's correction from past runs. The rough count's error depends on the model's
/// tokenizer: on the prototype's runs it counted Claude's input 24–49% low and Gemma's, Qwen's and
/// Gemini's 3–10% low, so it's worked out per model rather than by changing the count itself.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct InputCorrection {
    /// Real input tokens over the rough count, the mean of the runs'.
    pub factor: f64,
    #[specta(type = f64)]
    pub runs: u64,
}

impl InputCorrection {
    pub fn apply(&self, input_tokens: u64) -> u64 {
        (input_tokens as f64 * self.factor).round() as u64
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub cap_usd: f64,
    pub spent_usd: f64,
}

impl Budget {
    pub fn new(cap_usd: f64) -> Self {
        Self {
            cap_usd,
            spent_usd: 0.0,
        }
    }

    pub fn check(&self, estimate_usd: f64) -> Result<()> {
        if self.spent_usd + estimate_usd > self.cap_usd {
            return Err(BudgetExceeded(format!(
                "the next call (about ${estimate_usd:.4}) would take this run past its ${:.2} cap (${:.4} spent so far)",
                self.cap_usd, self.spent_usd
            ))
            .into());
        }
        Ok(())
    }

    pub fn add(&mut self, cost_usd: Option<f64>) {
        self.spent_usd += cost_usd.unwrap_or(0.0);
    }
}

/// The key's own spending limit, as set on it at OpenRouter, and its spend this month. Free: it
/// calls no model. The account's credit balance would need a management key, so it isn't here.
#[derive(Clone, Debug, Default, Serialize, Type)]
pub struct KeyInfo {
    pub usage_monthly: Option<f64>,
    /// None when the key has no limit of its own.
    pub limit: Option<f64>,
    pub limit_remaining: Option<f64>,
    /// How often the limit resets (`daily`, `weekly`, `monthly`); None when it never does.
    pub limit_reset: Option<String>,
}

pub struct OpenRouter {
    http: reqwest::Client,
    key: Option<String>,
    models: Option<BTreeMap<String, ModelInfo>>,
    pub budget: Budget,
    http_retries: u32,
    backoff: Duration,
}

impl OpenRouter {
    pub fn new(key: Option<String>, budget: Budget) -> Result<Self> {
        let http = reqwest::Client::builder()
            // A model that thinks at length can take 10 minutes over a chapter.
            .timeout(Duration::from_secs(1800))
            .connect_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            key,
            models: None,
            budget,
            http_retries: 3,
            backoff: Duration::from_secs(2),
        })
    }

    /// Errs when there's no key, so a Send can stop before it does anything.
    pub fn check_key(&self) -> Result<()> {
        self.key().map(drop)
    }

    fn key(&self) -> Result<&str> {
        self.key
            .as_deref()
            .filter(|key| !key.trim().is_empty())
            .context("Koharu has no OpenRouter API key: add it in Settings, Providers, OpenRouter's credential")
    }

    pub async fn model_info(&mut self, model: &str) -> Result<ModelInfo> {
        self.listed()
            .await?
            .get(model)
            .cloned()
            .with_context(|| format!("OpenRouter has no model {model:?}"))
    }

    /// The model `vendor`'s own API calls `name`, as OpenRouter lists it: `<vendor>/<name>`, or
    /// else the one of the vendor's whose ID differs only in case, punctuation and a snapshot's date, as
    /// Anthropic's `claude-sonnet-5-5` is OpenRouter's `anthropic/claude-sonnet-5.5`. None when the
    /// list has no such model; an error when the list didn't load.
    pub async fn vendor_model_info(
        &mut self,
        vendor: &str,
        name: &str,
    ) -> Result<Option<ModelInfo>> {
        let exact = format!("{vendor}/{name}");
        let models = self.listed().await?;
        if let Some(info) = models.get(&exact) {
            return Ok(Some(info.clone()));
        }
        let wanted = loose(name);
        Ok(models
            .iter()
            .find(|(id, _)| {
                id.strip_prefix(vendor)
                    .and_then(|rest| rest.strip_prefix('/'))
                    // `:free` and the like are other servings of the same model.
                    .is_some_and(|listed| !listed.contains(':') && loose(listed) == wanted)
            })
            .map(|(_, info)| info.clone()))
    }

    async fn listed(&mut self) -> Result<&BTreeMap<String, ModelInfo>> {
        if self.models.is_none() {
            let listed: Value = self
                .http
                .get(format!("{API}/models"))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let models = listed["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(ModelInfo::from_openrouter)
                .map(|info| (info.model.clone(), info))
                .collect();
            self.models = Some(models);
        }
        Ok(self.models.as_ref().expect("the list just loaded"))
    }

    /// Every model OpenRouter's public list has that answers in text, as (ID, name), for the
    /// picker's switch list. Free and keyless, as the prices are.
    pub async fn list(&self) -> Result<Vec<(String, String)>> {
        let listed: Value = self
            .http
            .get(format!("{API}/models"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(listed["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|model| {
                model["architecture"]["output_modalities"]
                    .as_array()
                    .is_none_or(|kinds| kinds.iter().any(|kind| kind == "text"))
            })
            .filter_map(|model| {
                let id = model["id"].as_str()?;
                let name = model["name"].as_str().unwrap_or(id);
                Some((id.to_owned(), name.to_owned()))
            })
            .collect())
    }

    pub async fn key_info(&self) -> Result<KeyInfo> {
        let response = self
            .http
            .get(format!("{API}/key"))
            .bearer_auth(self.key()?)
            .send()
            .await?;
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            bail!("OpenRouter {status}: {}", error_message(&body, &text));
        }
        let data = &body["data"];
        Ok(KeyInfo {
            usage_monthly: data["usage_monthly"].as_f64(),
            limit: data["limit"].as_f64(),
            limit_remaining: data["limit_remaining"].as_f64(),
            limit_reset: data["limit_reset"].as_str().map(str::to_owned),
        })
    }

    /// The prototype's `_post`: transport errors and other statuses are tried again with a growing
    /// pause, up to `http_retries` more times. The inner `Err` says why it never got through.
    async fn post(&self, body: &Value) -> Result<std::result::Result<Value, String>> {
        let mut error = "no attempt made".to_owned();
        for attempt in 0..=self.http_retries {
            if attempt > 0 {
                tokio::time::sleep(self.backoff * 2u32.pow(attempt - 1)).await;
            }
            let response = match self
                .http
                .post(format!("{API}/chat/completions"))
                .bearer_auth(self.key()?)
                .header("X-Title", APP_TITLE)
                .json(body)
                .send()
                .await
            {
                Ok(response) => response,
                Err(transport) => {
                    error = unreached("OpenRouter", transport);
                    continue;
                }
            };
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            let data: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if FATAL_STATUS.contains(&status) {
                bail!("OpenRouter {status}: {}", error_message(&data, &text));
            }
            if status != 200 {
                error = format!("OpenRouter {status}: {}", error_message(&data, &text));
                continue;
            }
            // Divergence: the prototype's `r.json()` raised here and ended the run. A body cut off
            // in transit is tried again instead, like any other transient failure.
            if !data.is_object() {
                error = "OpenRouter 200 with a reply that isn't JSON".to_owned();
                continue;
            }
            if !data["error"].is_null() && data["choices"].as_array().is_none_or(Vec::is_empty) {
                let code = &data["error"]["code"];
                let message = data["error"]["message"].as_str().unwrap_or_default();
                if code
                    .as_u64()
                    .is_some_and(|code| FATAL_STATUS.iter().any(|fatal| u64::from(*fatal) == code))
                {
                    bail!("OpenRouter {code}: {message}");
                }
                error = format!("OpenRouter error {code}: {message}");
                continue;
            }
            return Ok(Ok(data));
        }
        Ok(Err(format!(
            "{error} (after {} tries)",
            self.http_retries + 1
        )))
    }
}

/// A model ID without case, punctuation or a trailing date (`-20250929`, `-2024-08-06`).
fn loose(id: &str) -> String {
    let id = id.to_lowercase();
    let mut parts = id.split('-').collect::<Vec<_>>();
    let digits = |part: &str, count: usize| {
        part.len() == count && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    let n = parts.len();
    if n > 1 && digits(parts[n - 1], 8) {
        parts.pop();
    } else if n > 3 && digits(parts[n - 3], 4) && digits(parts[n - 2], 2) && digits(parts[n - 1], 2)
    {
        parts.truncate(n - 3);
    }
    parts
        .concat()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// Why a call got no answer at all, with the cause under it, such as a timeout.
fn unreached(name: &str, transport: reqwest::Error) -> String {
    format!(
        "{name} didn't answer: {:#}",
        anyhow::Error::from(transport.without_url())
    )
}

fn error_message(body: &Value, text: &str) -> String {
    match body["error"]["message"].as_str() {
        Some(message) => message.to_owned(),
        None => text.chars().take(200).collect(),
    }
}

impl Chat for OpenRouter {
    /// One call. Errs on what retrying can't fix (bad key, no credit, unknown model, budget); a
    /// call that still fails after its HTTP retries comes back with text None and the error logged.
    /// No temperature is sent, so every model samples at its own defaults. A
    /// reasoning effort goes only when the Send picked one, as `reasoning.effort`: Sonnet's Send
    /// sends none, since a set effort didn't beat the noise.
    async fn chat(&mut self, request: ChatRequest<'_>) -> Result<ChatResult> {
        let info = self.model_info(request.model).await?;
        let max_tokens = match info.max_output_tokens {
            Some(most) => request.max_tokens.min(most),
            None => request.max_tokens,
        };
        self.budget.check(info.cost(
            estimate_message_tokens(request.messages),
            info.with_reasoning(request.expected_output_tokens, request.effort),
        ))?;
        // Only providers that don't keep prompts for training, and only ones that honour every
        // request parameter, so JSON mode can't be silently dropped. An open-weight model is served
        // only at fp8 or better, so a Send gets the model rather than a 4-bit serving of it.
        let mut provider = json!({"data_collection": "deny", "require_parameters": true});
        if info.open_weights {
            provider["quantizations"] = json!(["fp8", "fp16", "bf16", "fp32"]);
        }
        let mut params = json!({
            "max_tokens": max_tokens,
            "provider": provider,
            "usage": {"include": true},
        });
        if request.reply == ReplyFormat::Lines {
            params["response_format"] = json!({"type": "json_object"});
        }
        if let Some(effort) = request.effort {
            params["reasoning"] = json!({"effort": effort});
        }
        let mut log = CallLog::new(&request, params.clone());
        let mut body =
            json!({"model": request.model, "messages": Wire::Chat.messages(request.messages)});
        for (name, value) in params.as_object().expect("params is an object") {
            body[name] = value.clone();
        }
        let started = Instant::now();
        let data = match self.post(&body).await? {
            Ok(data) => data,
            Err(error) => {
                log.error = Some(error);
                log.seconds = Some(seconds(started));
                return Ok(ChatResult { text: None, log });
            }
        };
        log.seconds = Some(seconds(started));
        read_reply(&mut log, &data);
        log.provider = data["provider"].as_str().map(str::to_owned);
        log.cost_usd = data["usage"]["cost"].as_f64();
        if log.cost_usd.is_none()
            && let (Some(input), Some(output)) = (log.input_tokens, log.output_tokens)
        {
            log.cost_usd = Some((info.cost(input, output) * 1e8).round() / 1e8);
            log.cost_from_list_price = true;
        }
        self.budget.add(log.cost_usd);
        Ok(ChatResult {
            text: log.output.clone(),
            log,
        })
    }
}

fn seconds(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0
}

/// What an OpenAI-style chat reply says about itself: the model served, the text and the tokens.
fn read_reply(log: &mut CallLog, data: &Value) {
    log.served_model = data["model"].as_str().map(str::to_owned);
    log.generation_id = data["id"].as_str().map(str::to_owned);
    let choice = &data["choices"][0];
    log.output = content(&choice["message"]);
    log.finish_reason = choice["finish_reason"].as_str().map(str::to_owned);
    let usage = &data["usage"];
    log.input_tokens = usage["prompt_tokens"].as_u64();
    log.output_tokens = usage["completion_tokens"].as_u64();
    log.reasoning_tokens = usage["completion_tokens_details"]["reasoning_tokens"].as_u64();
    log.cached_tokens = usage["prompt_tokens_details"]["cached_tokens"].as_u64();
}

/// A hosted API on the user's own key, the one upstream Koharu's provider for it keeps: Google's
/// Gemini API through its [OpenAI-compatible endpoint], OpenAI's, DeepSeek's and MiniMax's chat
/// completions, xAI's Responses API (as upstream's Grok provider calls it) and Anthropic's Messages
/// API. Not in the prototype. None of them lists prices, so a call is priced at the provider's list
/// price as OpenRouter's public model list has it for the same model (OpenRouter charges the
/// provider's own price), and a Send on the key has the same cap as on OpenRouter. A model that list
/// can't price still runs, unpriced and uncapped, with a warning ([`ModelInfo::unpriced`]). A key on a free
/// tier pays nothing, which Koharu can't tell from a paid one; its spend shows only in the
/// provider's console. A free tier's per-minute limit answers 429, which is waited out and tried
/// again like any other transient failure.
///
/// [OpenAI-compatible endpoint]: https://ai.google.dev/gemini-api/docs/openai
pub struct Hosted {
    http: reqwest::Client,
    source: Source,
    api: Api,
    key: String,
    /// Keyless: only its public price list is read.
    prices: OpenRouter,
    pub budget: Budget,
    http_retries: u32,
    backoff: Duration,
}

#[derive(Clone, Copy, Debug)]
struct Api {
    /// As upstream's provider is named, for messages.
    name: &'static str,
    url: &'static str,
    /// Whom OpenRouter's list names the provider's models after, as in `google/<name>`.
    vendor: &'static str,
    wire: Wire,
}

/// The Messages API version the calls are written to.
const ANTHROPIC_VERSION: &str = "2026-10-21";

impl Api {
    fn of(source: Source) -> Option<Self> {
        const fn api(
            name: &'static str,
            url: &'static str,
            vendor: &'static str,
            wire: Wire,
        ) -> Api {
            Api {
                name,
                url,
                vendor,
                wire,
            }
        }
        Some(match source {
            Source::Gemini => api(
                "Gemini",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
                "google",
                Wire::Chat,
            ),
            Source::OpenAi => api(
                "OpenAI",
                "https://api.openai.com/v1/chat/completions",
                "openai",
                Wire::Chat,
            ),
            Source::Claude => api(
                "Claude",
                "https://api.anthropic.com/v1/messages",
                "anthropic",
                Wire::Messages,
            ),
            Source::Grok => api(
                "Grok",
                "https://api.x.ai/v1/responses",
                "x-ai",
                Wire::Responses,
            ),
            Source::DeepSeek => api(
                "DeepSeek",
                "https://api.deepseek.com/chat/completions",
                "deepseek",
                Wire::Chat,
            ),
            Source::MiniMax => api(
                "MiniMax",
                "https://api.minimax.io/v1/chat/completions",
                "minimax",
                Wire::Chat,
            ),
            Source::OpenRouter | Source::LmStudio | Source::Ollama => return None,
        })
    }
}

impl Hosted {
    /// `source`'s API on `key`, the key upstream keeps under [`Source::prefix`]. Errs for a source
    /// that isn't a hosted API, and when there's no key, so a Send can stop before it does
    /// anything.
    pub fn new(source: Source, key: Option<String>, budget: Budget) -> Result<Self> {
        let api = Api::of(source).with_context(|| format!("{source:?} isn't a hosted API"))?;
        let key = key.filter(|key| !key.trim().is_empty()).with_context(|| {
            format!(
                "Koharu has no {0} API key: add it in Settings, Providers, {0}",
                api.name
            )
        })?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(1800))
            .connect_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            source,
            api,
            key,
            prices: OpenRouter::new(None, Budget::new(0.0))?,
            budget,
            http_retries: 3,
            backoff: Duration::from_secs(10),
        })
    }

    /// The provider's own name for `model` (`<prefix>/<name>`).
    fn name<'a>(&self, model: &'a str) -> &'a str {
        self.source
            .prefix()
            .and_then(|prefix| model.strip_prefix(prefix)?.strip_prefix('/'))
            .unwrap_or(model)
    }

    /// `model` (`<prefix>/<name>`) at the provider's list price. Google's API serves Gemma free on
    /// every tier, while OpenRouter lists other providers' prices for it, so Gemma costs 0 there. A
    /// model the list lacks, or every model while the list doesn't load, is [unpriced]: the user's
    /// own key serves it, so it runs, without a price, an estimate or a cap.
    ///
    /// [unpriced]: ModelInfo::unpriced
    pub async fn model_info(&mut self, model: &str) -> ModelInfo {
        let name = self.name(model);
        let listed = self.prices.vendor_model_info(self.api.vendor, name).await;
        let free = self.source == Source::Gemini && name.starts_with("gemma-");
        let mut info = match listed {
            Ok(Some(listed)) if !free => listed,
            listed => {
                let unpriced = (!free).then(|| {
                    let why = match &listed {
                        Err(error) => format!("OpenRouter's price list didn't load ({error:#})"),
                        Ok(_) => format!("OpenRouter's price list has no {name}"),
                    };
                    format!(
                        "{why}, so Koharu can't estimate it or hold it to the cap. What it costs \
                         shows in {}'s console.",
                        self.api.name
                    )
                });
                ModelInfo {
                    model: String::new(),
                    input_per_token: 0.0,
                    output_per_token: 0.0,
                    max_output_tokens: None,
                    parameters: None,
                    open_weights: false,
                    turns_off: false,
                    // OpenRouter's list still says what Gemma takes, where it lists it.
                    input_modalities: listed
                        .ok()
                        .flatten()
                        .and_then(|listed| listed.input_modalities),
                    unpriced,
                }
            }
        };
        info.model = model.to_owned();
        info
    }

    /// The call's parameters, as the run log keeps them: all of the body but the model and the
    /// messages. JSON mode where the API has one, as on OpenRouter.
    fn params(&self, request: &ChatRequest<'_>, max_tokens: u64) -> Value {
        let lines = request.reply == ReplyFormat::Lines;
        let mut params = json!({});
        match self.api.wire {
            Wire::Chat => {
                // OpenAI's reasoning models refuse `max_tokens`, and MiniMax calls it legacy.
                let most = if matches!(self.source, Source::OpenAi | Source::MiniMax) {
                    "max_completion_tokens"
                } else {
                    "max_tokens"
                };
                params[most] = json!(max_tokens);
                if self.source == Source::MiniMax {
                    // Its thinking in `reasoning_content`, not in the reply in <think> tags.
                    params["reasoning_split"] = json!(true);
                } else if lines {
                    // MiniMax's chat completions have no JSON mode (upstream asks for a schema only
                    // of MiniMax-Text-01), so there the prompt alone asks for the JSON.
                    params["response_format"] = json!({"type": "json_object"});
                }
                match request.effort {
                    // DeepSeek takes thinking on or off, not an effort, as upstream sends it.
                    Some(effort) if self.source == Source::DeepSeek => {
                        let kind = if effort == OFF { "disabled" } else { "enabled" };
                        params["thinking"] = json!({"type": kind});
                    }
                    Some(effort) => params["reasoning_effort"] = json!(effort),
                    None => {}
                }
            }
            Wire::Messages => {
                params["max_tokens"] = json!(max_tokens);
                // Divergence from OpenRouter's JSON mode: Anthropic's structured outputs take no
                // open-ended object, so each call would need a schema of its every line ID. The
                // prompt asks for the JSON alone, and a reply in a Markdown fence is unwrapped.
                match request.effort {
                    Some(OFF) => params["thinking"] = json!({"type": "disabled"}),
                    Some(effort) => {
                        params["thinking"] = json!({"type": "adaptive"});
                        params["output_config"] = json!({"effort": effort});
                    }
                    None => {}
                }
            }
            Wire::Responses => {
                params["max_output_tokens"] = json!(max_tokens);
                params["store"] = json!(false);
                if lines {
                    params["text"] = json!({"format": {
                        "type": "json_schema", "name": "translations", "strict": true,
                        "schema": lines_schema(request),
                    }});
                }
                if let Some(effort) = request.effort {
                    params["reasoning"] = json!({"effort": effort});
                }
            }
        }
        params
    }

    fn body(&self, request: &ChatRequest<'_>, params: &Value) -> Value {
        let model = self.name(request.model);
        let wire = self.api.wire;
        let mut body = match wire {
            Wire::Chat => json!({"model": model, "messages": wire.messages(request.messages)}),
            Wire::Responses => json!({"model": model, "input": wire.messages(request.messages)}),
            Wire::Messages => {
                // Anthropic takes the system prompt beside the messages, not among them.
                let (system, messages): (Vec<_>, Vec<_>) = request
                    .messages
                    .iter()
                    .partition(|message| message.role == "system");
                let mut body = json!({"model": model, "messages": wire.messages(messages)});
                if !system.is_empty() {
                    body["system"] = json!(
                        system
                            .iter()
                            .map(|message| message.content.as_str())
                            .collect::<Vec<_>>()
                            .join("\n\n")
                    );
                }
                body
            }
        };
        for (name, value) in params.as_object().expect("params is an object") {
            body[name] = value.clone();
        }
        body
    }

    /// OpenRouter's `post`: transport errors and other statuses are tried again with a growing
    /// pause, up to `http_retries` more times. The inner `Err` says why it never got through.
    async fn post(&self, body: &Value) -> Result<std::result::Result<Value, String>> {
        let name = self.api.name;
        let mut error = "no attempt made".to_owned();
        for attempt in 0..=self.http_retries {
            if attempt > 0 {
                tokio::time::sleep(self.backoff * 2u32.pow(attempt - 1)).await;
            }
            let http = self.http.post(self.api.url).json(body);
            let http = if self.api.wire == Wire::Messages {
                http.header("x-api-key", &self.key)
                    .header("anthropic-version", ANTHROPIC_VERSION)
            } else {
                http.bearer_auth(&self.key)
            };
            let response = match http.send().await {
                Ok(response) => response,
                Err(transport) => {
                    error = unreached(name, transport);
                    continue;
                }
            };
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            // Gemini's OpenAI-compatible errors come as a list of one.
            let data: Value = match serde_json::from_str(&text).unwrap_or(Value::Null) {
                Value::Array(mut list) if !list.is_empty() => list.swap_remove(0),
                data => data,
            };
            if FATAL_STATUS.contains(&status) {
                bail!("{name} {status}: {}", error_message(&data, &text));
            }
            if status != 200 || !data.is_object() {
                error = format!("{name} {status}: {}", error_message(&data, &text));
                continue;
            }
            return Ok(Ok(data));
        }
        Ok(Err(format!(
            "{error} (after {} tries)",
            self.http_retries + 1
        )))
    }

    /// What the reply says about itself, as [`read_reply`] reads an OpenAI-style one. Output tokens
    /// count the thinking, as OpenRouter's do, and a reply cut off at its most tokens finishes with
    /// `length`, as theirs does, for an ask to tell.
    fn read(&self, log: &mut CallLog, data: &Value) {
        log.served_model = data["model"].as_str().map(str::to_owned);
        log.generation_id = data["id"].as_str().map(str::to_owned);
        match self.api.wire {
            Wire::Chat => {
                read_reply(log, data);
                // Google's completion_tokens leaves out the thinking, which it bills as output: the
                // rest of total_tokens. The other APIs' totals add up.
                if let (Some(input), Some(output), Some(total)) = (
                    log.input_tokens,
                    log.output_tokens,
                    data["usage"]["total_tokens"].as_u64(),
                ) && total > input + output
                {
                    log.reasoning_tokens = Some(total - input - output);
                    log.output_tokens = Some(total - input);
                }
            }
            Wire::Messages => {
                let texts = data["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block["type"] == "text")
                    .filter_map(|block| block["text"].as_str())
                    .collect::<Vec<_>>();
                log.output = (!texts.is_empty()).then(|| texts.concat());
                log.finish_reason = data["stop_reason"].as_str().map(|reason| {
                    if reason == "max_tokens" {
                        "length"
                    } else {
                        reason
                    }
                    .to_owned()
                });
                // Anthropic counts cached input apart from the rest.
                let usage = &data["usage"];
                let cached = usage["cache_read_input_tokens"].as_u64();
                log.input_tokens = usage["input_tokens"].as_u64().map(|input| {
                    input
                        + cached.unwrap_or(0)
                        + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0)
                });
                log.output_tokens = usage["output_tokens"].as_u64();
                log.cached_tokens = cached;
            }
            Wire::Responses => {
                let texts = data["output"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item["content"].as_array())
                    .flatten()
                    .filter(|part| part["type"] == "output_text")
                    .filter_map(|part| part["text"].as_str())
                    .collect::<Vec<_>>();
                log.output = (!texts.is_empty()).then(|| texts.concat());
                log.finish_reason = if data["incomplete_details"]["reason"] == "max_output_tokens" {
                    Some("length".to_owned())
                } else {
                    data["status"].as_str().map(str::to_owned)
                };
                let usage = &data["usage"];
                log.input_tokens = usage["input_tokens"].as_u64();
                log.output_tokens = usage["output_tokens"].as_u64();
                log.reasoning_tokens = usage["output_tokens_details"]["reasoning_tokens"].as_u64();
                log.cached_tokens = usage["input_tokens_details"]["cached_tokens"].as_u64();
            }
        }
    }
}

impl Chat for Hosted {
    /// One call, retried as OpenRouter's are. Errs on what retrying can't fix (bad key, unknown
    /// model, an effort the model doesn't take, the budget); a call that still fails comes back
    /// with text None and the error logged. No temperature is sent.
    async fn chat(&mut self, request: ChatRequest<'_>) -> Result<ChatResult> {
        let info = self.model_info(request.model).await;
        let max_tokens = match info.max_output_tokens {
            Some(most) => request.max_tokens.min(most),
            None => request.max_tokens,
        };
        // An unpriced model's cost reads as 0, so the cap never stops it, as its warning said.
        self.budget.check(info.cost(
            estimate_message_tokens(request.messages),
            info.with_reasoning(request.expected_output_tokens, request.effort),
        ))?;
        let params = self.params(&request, max_tokens);
        let mut log = CallLog::new(&request, params.clone());
        log.provider = self.source.prefix().map(str::to_owned);
        let body = self.body(&request, &params);
        let started = Instant::now();
        let data = match self.post(&body).await? {
            Ok(data) => data,
            Err(error) => {
                log.error = Some(error);
                log.seconds = Some(seconds(started));
                return Ok(ChatResult { text: None, log });
            }
        };
        log.seconds = Some(seconds(started));
        self.read(&mut log, &data);
        // An unpriced call's cost stays None in the run log: unknown, not free.
        if let (Some(input), Some(output), None) =
            (log.input_tokens, log.output_tokens, &info.unpriced)
        {
            log.cost_usd = Some((info.cost(input, output) * 1e8).round() / 1e8);
            log.cost_from_list_price = true;
        }
        self.budget.add(log.cost_usd);
        Ok(ChatResult {
            text: log.output.clone(),
            log,
        })
    }
}

/// A JSON schema for a reply of exactly the call's line IDs, in reading order, each a string.
fn lines_schema(request: &ChatRequest<'_>) -> Value {
    let ids = request
        .inputs
        .lines
        .iter()
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    let properties = ids
        .iter()
        .map(|id| ((*id).to_owned(), json!({"type": "string"})))
        .collect::<serde_json::Map<_, _>>();
    json!({"type": "object", "properties": properties, "required": ids,
           "additionalProperties": false})
}

/// The server behind one of upstream's providers on this PC. LM Studio's provider is LM Studio;
/// behind the OpenAI-compatible one, [`LocalServer::open_ai_compatible`] asks which answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LocalKind {
    LmStudio,
    Ollama,
    /// Unsloth Studio, with its own load and status API beside the OpenAI one.
    Unsloth,
    /// Any other OpenAI-compatible server: Send and Ask call it, but it doesn't say what it has
    /// loaded, so Koharu can't load or unload its models.
    OpenAiCompatible,
}

impl LocalKind {
    /// Its name in messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::LmStudio => "LM Studio",
            Self::Ollama => "Ollama",
            Self::Unsloth => "Unsloth Studio",
            Self::OpenAiCompatible => "the OpenAI-compatible server",
        }
    }

    /// Whether Koharu can ask it what's loaded, and load and unload its models.
    pub fn manages(self) -> bool {
        self != Self::OpenAiCompatible
    }
}

/// How long a server on this PC gets to say something about itself.
const ANSWERS: Duration = Duration::from_secs(10);
/// How long Unsloth Studio gets for a list it reads every model folder for.
const SCANS_DISK: Duration = Duration::from_secs(60);

/// A model on this PC behind an OpenAI-compatible server, called as OpenRouter is: the prototype's
/// `cfmt.llm.LocalServer`. Nothing is paid, so every call costs 0. LM Studio takes
/// a JSON schema but no JSON mode, so a call asks for an object with exactly its lines' IDs, in
/// reading order, each a string. A chapter can take an hour on the PC, so a call never times out.
///
/// It also loads and unloads its models, through the server's own API rather than the OpenAI one:
/// LM Studio's REST API ([list], [load], [unload]), Ollama's ([ps], [generate]) and Unsloth
/// Studio's (`/v1/status`, `/api/models/local`, `/v1/load`, `/v1/unload`).
///
/// [list]: https://lmstudio.ai/docs/developer/rest/list
/// [load]: https://lmstudio.ai/docs/developer/rest/load
/// [unload]: https://lmstudio.ai/docs/developer/rest/unload
/// [ps]: https://docs.ollama.com/api/ps
/// [generate]: https://docs.ollama.com/api/generate
pub struct LocalServer {
    http: reqwest::Client,
    /// `lmstudio` or `ollama`: the Send source's saved name, the run log's provider, and the
    /// prefix of the model's name there. `ollama` stands for whatever answers at the
    /// OpenAI-compatible provider, since saved asks and runs keep it; `kind` says which that is.
    provider: &'static str,
    kind: LocalKind,
    chat_url: String,
    /// The server's own API, without `/v1`.
    root: String,
    key: Option<String>,
}

/// A local model's state on its server.
#[derive(Clone, Debug, Serialize, Type)]
pub struct LocalModel {
    pub loaded: bool,
    /// The context it's loaded with, in tokens.
    #[specta(type = Option<f64>)]
    pub context_length: Option<u64>,
}

impl LocalServer {
    fn new(
        provider: &'static str,
        kind: LocalKind,
        chat_url: String,
        root: &str,
        key: Option<String>,
    ) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            provider,
            kind,
            chat_url,
            root: root.to_owned(),
            key,
        })
    }

    /// LM Studio, at upstream's LM Studio provider's base URL, which has no `/v1`.
    pub fn lm_studio(base: &str, key: Option<String>) -> Result<Self> {
        let base = base.trim_end_matches('/');
        let chat_url = format!("{base}/v1/chat/completions");
        Self::new("lmstudio", LocalKind::LmStudio, chat_url, base, key)
    }

    /// Whatever answers at upstream's OpenAI-compatible provider, whose base URL has `/v1`. It
    /// asks which server that is, so each is called in its own terms: Unsloth Studio answers
    /// `/v1/status` with the provider's key, Ollama answers `/api/ps`, and anything else is a plain
    /// OpenAI-compatible server. What they answer with tells, not that they answer: LM Studio gives
    /// a 200 with an error for any path. The first two take chat under `/v1` only, so an address
    /// without it, which their other calls work with, does for chat too. Errs when nothing answers
    /// at the address.
    pub async fn open_ai_compatible(base: &str, key: Option<String>) -> Result<Self> {
        let base = base.trim_end_matches('/');
        let chat_url = format!("{base}/chat/completions");
        let root = base.strip_suffix("/v1").unwrap_or(base);
        let mut server = Self::new("ollama", LocalKind::OpenAiCompatible, chat_url, root, key)?;
        server.kind = if server.probe("/v1/status").await?["serving"].is_array() {
            LocalKind::Unsloth
        } else if server.probe("/api/ps").await?["models"].is_array() {
            LocalKind::Ollama
        } else {
            LocalKind::OpenAiCompatible
        };
        if server.kind != LocalKind::OpenAiCompatible {
            server.chat_url = format!("{root}/v1/chat/completions");
        }
        Ok(server)
    }

    pub fn kind(&self) -> LocalKind {
        self.kind
    }

    /// A model on this PC costs nothing.
    pub fn model_info(model: &str) -> ModelInfo {
        ModelInfo {
            model: model.to_owned(),
            input_per_token: 0.0,
            output_per_token: 0.0,
            max_output_tokens: None,
            parameters: None,
            open_weights: true,
            // The server says, for each model: `turns_off` and `reads_images`.
            turns_off: false,
            input_modalities: None,
            unpriced: None,
        }
    }

    /// Whether `model` reads images, as the server says: LM Studio's model list has
    /// `capabilities.vision`, Ollama's `/api/show` lists `vision` among its capabilities, and
    /// Unsloth Studio's status has `is_vision` for a loaded model. A server that doesn't answer
    /// leaves it unknown, which isn't an error.
    pub async fn reads_images(&self, model: &str) -> ReadsImages {
        let server = self.kind.name();
        let listed = async {
            match self.kind {
                LocalKind::LmStudio => {
                    let data = self.call("/api/v1/models", None).await?;
                    Ok::<_, anyhow::Error>(Some(
                        data["models"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|listed| listed["key"] == model)
                            .is_some_and(|listed| listed["capabilities"]["vision"] == true),
                    ))
                }
                LocalKind::Ollama => {
                    let data = self
                        .call("/api/show", Some(json!({"model": model})))
                        .await?;
                    Ok(Some(data["capabilities"].as_array().is_some_and(|kinds| {
                        kinds.iter().any(|kind| kind == "vision")
                    })))
                }
                LocalKind::Unsloth => Ok(self
                    .unsloth_status(model)
                    .await?
                    .map(|status| status["is_vision"] == true)),
                LocalKind::OpenAiCompatible => Ok(None),
            }
        };
        match listed.await {
            Ok(Some(true)) => ReadsImages::YES,
            Ok(Some(false)) => ReadsImages::no(format!(
                "This model doesn't read images: {server} lists no vision for it."
            )),
            Ok(None) if self.kind == LocalKind::Unsloth => ReadsImages::no(
                "Unsloth Studio says whether a model reads images only while it's loaded: load it first.",
            ),
            Ok(None) => ReadsImages::no(
                "This server doesn't say whether its models read images, so pages aren't sent to it.",
            ),
            Err(_) => ReadsImages::no(format!(
                "{server} didn't answer, so it isn't known whether this model reads images."
            )),
        }
    }

    /// Whether reasoning can be turned off for `model`, as the server says: LM Studio lists
    /// `off` among a model's reasoning options, an Ollama `thinking` model takes `none` as
    /// thinking off, and Unsloth Studio turns off a loaded model's reasoning when it isn't always
    /// on. All take `reasoning_effort: "none"` on the OpenAI-style call (LM Studio refuses its own
    /// `off` there). Ollama's GPT-OSS can't stop thinking and reads `none` as low. A plain
    /// OpenAI-compatible server doesn't say, so Off isn't offered there.
    pub async fn turns_off(&self, model: &str) -> Result<bool> {
        match self.kind {
            LocalKind::LmStudio => {
                let data = self.call("/api/v1/models", None).await?;
                let listed = data["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|listed| listed["key"] == model)
                    .with_context(|| format!("LM Studio has no model {model}"))?;
                Ok(listed["capabilities"]["reasoning"]["allowed_options"]
                    .as_array()
                    .is_some_and(|options| options.iter().any(|option| option == "off")))
            }
            LocalKind::Ollama => {
                let data = self
                    .call("/api/show", Some(json!({"model": model})))
                    .await?;
                Ok(data["capabilities"]
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|kind| kind == "thinking")))
            }
            LocalKind::Unsloth => {
                let status = self.unsloth_status(model).await?.with_context(|| {
                    "Unsloth Studio says whether reasoning turns off only while the model is loaded"
                })?;
                Ok(status["supports_reasoning"] == true && status["reasoning_always_on"] != true)
            }
            LocalKind::OpenAiCompatible => Ok(false),
        }
    }

    /// Unsloth Studio's status for `model` while it's loaded: its context, `is_vision` and
    /// reasoning. None when it isn't loaded, since the status of a model it doesn't serve is the
    /// active model's.
    async fn unsloth_status(&self, model: &str) -> Result<Option<Value>> {
        let Some(serving) = self.unsloth_serving(model).await? else {
            return Ok(None);
        };
        Ok(Some(
            self.request("/v1/status", &[("model", &serving.name)], None, ANSWERS)
                .await?,
        ))
    }

    /// How Unsloth Studio serves `model` while it's loaded; None when it doesn't. A model loaded
    /// from a local copy is served under a name of its own (its folder and quant), so it's found
    /// by the handle it was loaded by, which the status gives as its checkpoint. Errs when the
    /// local copies can't be listed: whether it's loaded isn't known then.
    async fn unsloth_serving(&self, model: &str) -> Result<Option<Serving>> {
        let status = self.call("/v1/status", None).await?;
        if let Some(serving) = unsloth_serving(&status, model, None) {
            return Ok(Some(serving));
        }
        if status["serving"].as_array().is_none_or(Vec::is_empty) {
            return Ok(None);
        }
        let copy = self.unsloth_copy(model).await?;
        Ok(unsloth_serving(&status, model, copy.as_ref()))
    }

    /// The name a call to `model` goes out under. Unsloth Studio answers for a loaded local copy only
    /// by the name it serves it by, and refuses the one its own list has; a model that isn't loaded
    /// keeps its name, for Unsloth Studio to load if it's set to, or to refuse.
    async fn answers_to(&self, model: &str) -> Result<String> {
        let serving = match self.kind {
            LocalKind::Unsloth => self.unsloth_serving(model).await?,
            _ => None,
        };
        Ok(serving.map_or_else(|| model.to_owned(), |serving| serving.name))
    }

    /// The ones of `models`, the server's OpenAI-style list, that only repeat another: while Unsloth
    /// Studio has a local copy loaded, it lists it a second time under the name it serves it by,
    /// which is gone, and loads nothing, once it's unloaded.
    pub async fn repeated(&self, models: &[String]) -> Result<Vec<String>> {
        if self.kind != LocalKind::Unsloth {
            return Ok(Vec::new());
        }
        let status = self.call("/v1/status", None).await?;
        // Only then is the slow list of local copies worth asking for.
        if unsloth_lookalikes(&status, models).is_empty() {
            return Ok(Vec::new());
        }
        let list = self
            .request("/api/models/local", &[], None, SCANS_DISK)
            .await?;
        Ok(unsloth_repeated(&status, &list, models))
    }

    /// `model`'s complete copy on this PC, as Unsloth Studio lists it; None when there is none.
    async fn unsloth_copy(&self, model: &str) -> Result<Option<UnslothCopy>> {
        let list = self
            .request("/api/models/local", &[], None, SCANS_DISK)
            .await?;
        Ok(unsloth_copy(&list, model))
    }

    /// What `/v1/load` takes to load `model` from its copy on this PC, with the run settings saved
    /// for it. The copy's own handle, since the OpenAI-style list's ID names a Hugging Face repo,
    /// which Unsloth Studio would look for in its download cache, and download when it isn't there,
    /// even for a model it found in LM Studio's folder. Errs rather than have anything downloaded.
    async fn unsloth_load(&self, model: &str) -> Result<Value> {
        let copy = self.unsloth_copy(model).await?.with_context(|| {
            format!(
                "Unsloth Studio has no complete copy of {model} on this PC, so Koharu doesn't load it: Unsloth Studio would download it"
            )
        })?;
        let quant = if copy.by_repo {
            // Loaded by its repo alone, Unsloth Studio takes its favourite of the quants the repo
            // has online, and downloads it when this PC has another.
            let list = self.request("/v1/models", &[], None, SCANS_DISK).await?;
            Some(unsloth_quant(&list, model).with_context(|| {
                format!(
                    "Unsloth Studio doesn't say which quant of {model} is on this PC, so Koharu doesn't load it: Unsloth Studio could download another"
                )
            })?)
        } else {
            copy.quant
        };
        let mut body = json!({"model_path": copy.handle, "use_saved_settings": true});
        if let Some(quant) = quant {
            body["gguf_variant"] = json!(quant);
        }
        Ok(body)
    }

    /// What the server answers `path` with (a GET, with the key), so [`Self::open_ai_compatible`]
    /// can tell which server it is: null for a refusal or anything but JSON. Errs only when nothing
    /// answers at the address.
    async fn probe(&self, path: &str) -> Result<Value> {
        let mut http = self
            .http
            .get(format!("{}{path}", self.root))
            .timeout(ANSWERS);
        if let Some(key) = &self.key {
            http = http.bearer_auth(key);
        }
        let response = http.send().await.map_err(|_| {
            anyhow!(
                "Nothing answered at {}. Start the server set as the OpenAI-compatible provider, or fix its address in Settings, Providers",
                self.root
            )
        })?;
        if !response.status().is_success() {
            return Ok(Value::Null);
        }
        Ok(response.json().await.unwrap_or(Value::Null))
    }

    async fn call(&self, path: &str, body: Option<Value>) -> Result<Value> {
        self.request(path, &[], body, ANSWERS).await
    }

    /// A call to the server's own API: a POST with `body`, which can load a model and so takes as
    /// long as it takes, else a GET, given up after `wait`.
    async fn request(
        &self,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        wait: Duration,
    ) -> Result<Value> {
        let server = self.kind.name();
        let url = format!("{}{path}", self.root);
        let mut http = match &body {
            Some(body) => self.http.post(&url).json(body),
            None => self.http.get(&url).timeout(wait),
        }
        .query(query);
        if let Some(key) = &self.key {
            http = http.bearer_auth(key);
        }
        // Without the transport's own chain (URL, OS error code): the user needs what to do.
        let response = http.send().await.map_err(|_| {
            anyhow!(
                "{server} didn't answer at {0}. Start {server}, or fix its address in Settings, Providers",
                self.root
            )
        })?;
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        let data: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            // Ollama's error is a string, Unsloth Studio's (FastAPI's) a `detail`.
            let message = data["error"]
                .as_str()
                .or(data["detail"].as_str())
                .map_or_else(|| error_message(&data, &text), str::to_owned);
            bail!("{server} {status}: {message}");
        }
        if let Some((status, message)) = late_failure(&data) {
            bail!("{server} {status}: {message}");
        }
        Ok(data)
    }

    /// Whether `model` (its name on the server) is loaded, and with what context. Errs on a plain
    /// OpenAI-compatible server, which doesn't say: check [`LocalKind::manages`] first.
    pub async fn state(&self, model: &str) -> Result<LocalModel> {
        match self.kind {
            LocalKind::LmStudio => {
                let data = self.call("/api/v1/models", None).await?;
                let listed = data["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|listed| listed["key"] == model)
                    .with_context(|| format!("LM Studio has no model {model}"))?;
                let instance = listed["loaded_instances"]
                    .as_array()
                    .and_then(|i| i.first());
                Ok(LocalModel {
                    loaded: instance.is_some(),
                    context_length: instance.and_then(|i| i["config"]["context_length"].as_u64()),
                })
            }
            LocalKind::Ollama => {
                let data = self.call("/api/ps", None).await?;
                let running = data["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|running| running["name"] == model || running["model"] == model);
                Ok(LocalModel {
                    loaded: running.is_some(),
                    context_length: running.and_then(|r| r["context_length"].as_u64()),
                })
            }
            LocalKind::Unsloth => {
                let status = self.unsloth_status(model).await?;
                Ok(LocalModel {
                    loaded: status.is_some(),
                    context_length: status.and_then(|status| status["context_length"].as_u64()),
                })
            }
            LocalKind::OpenAiCompatible => {
                bail!("This OpenAI-compatible server doesn't say what it has loaded")
            }
        }
    }

    /// Loads `model` until it's unloaded. LM Studio loads it with `context` tokens, unloading it
    /// first if it's loaded with fewer; its own just-in-time load would use its default, as None
    /// does. Ollama loads it with its own default context, which `context` doesn't change: a Send's
    /// OpenAI-style call can't set one, so Ollama would load the model again at its default.
    /// Unsloth Studio loads it with the run settings saved for it there, context included, which
    /// the user tuned for this PC.
    pub async fn load(&self, model: &str, context: Option<u64>) -> Result<LocalModel> {
        match self.kind {
            LocalKind::LmStudio => {}
            LocalKind::Ollama => {
                self.call(
                    "/api/generate",
                    Some(json!({"model": model, "keep_alive": -1})),
                )
                .await?;
                return self.state(model).await;
            }
            LocalKind::Unsloth => {
                let body = self.unsloth_load(model).await?;
                self.call("/v1/load", Some(body)).await?;
                return self.state(model).await;
            }
            LocalKind::OpenAiCompatible => {
                bail!("Koharu can't load models on this OpenAI-compatible server")
            }
        }
        let state = self.state(model).await?;
        let enough = context
            .is_none_or(|context| state.context_length.is_some_and(|loaded| loaded >= context));
        if state.loaded && enough {
            return Ok(state);
        }
        if state.loaded {
            self.unload(model).await?;
        }
        let mut body = json!({"model": model, "echo_load_config": true});
        if let Some(context) = context {
            body["context_length"] = json!(context);
        }
        let data = self.call("/api/v1/models/load", Some(body)).await?;
        Ok(LocalModel {
            loaded: true,
            context_length: data["load_config"]["context_length"].as_u64(),
        })
    }

    /// Unloads every instance of `model`, and says whether any was loaded. A model the server
    /// doesn't list has nothing loaded, so it isn't an error, and neither is a plain
    /// OpenAI-compatible server, where Koharu can't unload anything.
    pub async fn unload(&self, model: &str) -> Result<bool> {
        match self.kind {
            LocalKind::LmStudio => {}
            LocalKind::Ollama | LocalKind::Unsloth => {
                // Asked first: a `keep_alive: 0` generate for a model Ollama hasn't loaded would
                // load it to unload it.
                if !self.state(model).await?.loaded {
                    return Ok(false);
                }
                if self.kind == LocalKind::Ollama {
                    self.call(
                        "/api/generate",
                        Some(json!({"model": model, "keep_alive": 0})),
                    )
                    .await?;
                } else if let Some(serving) = self.unsloth_serving(model).await? {
                    self.call(
                        "/v1/unload",
                        Some(json!({"model_path": serving.checkpoint})),
                    )
                    .await?;
                }
                return Ok(true);
            }
            LocalKind::OpenAiCompatible => return Ok(false),
        }
        let data = self.call("/api/v1/models", None).await?;
        let instances = loaded_instances(&data, model);
        for instance in &instances {
            self.call(
                "/api/v1/models/unload",
                Some(json!({"instance_id": instance})),
            )
            .await?;
        }
        Ok(!instances.is_empty())
    }
}

/// The IDs of `model`'s loaded instances in LM Studio's model list; none when it isn't listed.
fn loaded_instances(list: &Value, model: &str) -> Vec<String> {
    list["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|listed| listed["key"] == model)
        .flat_map(|listed| {
            listed["loaded_instances"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|instance| instance["id"].as_str().map(str::to_owned))
        .collect()
}

/// A failure Unsloth Studio found only after it had answered 200, its status and message: a load or
/// an unload that takes over 15 seconds is answered at once, and how it ended comes in the body.
fn late_failure(data: &Value) -> Option<(u64, String)> {
    let late = data.get("_deferred_error")?;
    let detail = &late["detail"];
    let message = detail
        .as_str()
        .or(detail["message"].as_str())
        .map_or_else(|| detail.to_string(), str::to_owned);
    Some((late["status_code"].as_u64().unwrap_or(500), message))
}

/// A model's complete copy on this PC, in Unsloth Studio's local model list.
#[derive(Debug, PartialEq)]
struct UnslothCopy {
    /// The ID Unsloth Studio loads it by.
    handle: String,
    /// The quant picked, when the model's name has one (`<repo>:<quant>`): a copy can hold several.
    quant: Option<String>,
    /// Whether the handle is the GGUF's Hugging Face repo, as in Unsloth Studio's own download
    /// cache, so that loading it can download.
    by_repo: bool,
}

/// `model`'s copy in Unsloth Studio's local model list: a complete one under its name, or under its
/// repo when the name ends in a quant. A copy in a folder of the user's, such as LM Studio's, comes
/// before one in Unsloth Studio's download cache: it's the one the user picks in Unsloth Studio, so
/// its saved run settings are there.
fn unsloth_copy(list: &Value, model: &str) -> Option<UnslothCopy> {
    let rows = list["models"].as_array()?;
    let find = |name: &str, quant: Option<&str>| {
        let copies = rows
            .iter()
            .filter(|row| row["partial"] != true)
            .filter(|row| {
                row["model_id"]
                    .as_str()
                    .is_some_and(|id| id.eq_ignore_ascii_case(name))
            })
            .collect::<Vec<_>>();
        let row = copies
            .iter()
            .find(|row| row["source"] != "hf_cache")
            .or(copies.first())?;
        Some(UnslothCopy {
            handle: row["id"].as_str()?.to_owned(),
            quant: quant.map(str::to_owned),
            by_repo: row["source"] == "hf_cache"
                && row["id"] == row["model_id"]
                && row["model_format"] == "gguf",
        })
    };
    find(model, None).or_else(|| {
        let (repo, quant) = model.rsplit_once(':')?;
        find(repo, Some(quant))
    })
}

/// The quant of `model` that's on this PC, as Unsloth Studio's OpenAI-style list has it: the one its
/// name picks, else the one Unsloth Studio takes of those on the disk.
fn unsloth_quant(list: &Value, model: &str) -> Option<String> {
    list["data"].as_array()?.iter().find(|row| {
        row["id"]
            .as_str()
            .is_some_and(|id| id.eq_ignore_ascii_case(model))
    })?["quant"]
        .as_str()
        .map(str::to_owned)
}

/// A model Unsloth Studio serves: the name it answers to, and the checkpoint it was loaded from,
/// which unloads it.
#[derive(Debug, PartialEq)]
struct Serving {
    name: String,
    checkpoint: String,
}

/// How Unsloth Studio's status serves `model`: under its own name, as a model loaded by its repo
/// is, or from `copy`, its local copy, in the quant picked.
fn unsloth_serving(status: &Value, model: &str, copy: Option<&UnslothCopy>) -> Option<Serving> {
    let names = status["serving"].as_array()?;
    names.iter().enumerate().find_map(|(index, name)| {
        let name = name.as_str()?;
        let checkpoint = status["serving_checkpoints"][index]
            .as_str()
            .unwrap_or(name);
        let quant = status["serving_quants"][index].as_str();
        let from_copy = copy.is_some_and(|copy| {
            // Two quants of one copy at once have theirs after the handle.
            let handle = quant
                .and_then(|quant| checkpoint.strip_suffix(quant)?.strip_suffix(':'))
                .unwrap_or(checkpoint);
            let picked = match (&copy.quant, quant) {
                (Some(picked), Some(quant)) => picked.eq_ignore_ascii_case(quant),
                _ => true,
            };
            (copy.handle == checkpoint || copy.handle == handle) && picked
        });
        let found =
            name.eq_ignore_ascii_case(model) || checkpoint.eq_ignore_ascii_case(model) || from_copy;
        found.then(|| Serving {
            name: name.to_owned(),
            checkpoint: checkpoint.to_owned(),
        })
    })
}

/// The models Unsloth Studio may serve under a name that's also in `models`: that name, without its
/// quant, and the listed model whose repo is called the same.
fn unsloth_lookalikes<'a>(status: &'a Value, models: &'a [String]) -> Vec<(&'a str, &'a str)> {
    let Some(names) = status["serving"].as_array() else {
        return Vec::new();
    };
    names
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let name = name.as_str()?;
            Some(
                status["serving_quants"][index]
                    .as_str()
                    .and_then(|quant| name.strip_suffix(quant)?.strip_suffix(':'))
                    .unwrap_or(name),
            )
        })
        .filter(|name| models.iter().any(|model| model.eq_ignore_ascii_case(name)))
        .flat_map(|name| {
            models
                .iter()
                .filter(move |model| {
                    model
                        .rsplit_once('/')
                        .is_some_and(|(_, repo)| repo.eq_ignore_ascii_case(name))
                })
                .map(move |model| (name, model.as_str()))
        })
        .collect()
}

/// The ones of `models` that are only the name Unsloth Studio serves another of them by, each with
/// its quants (`<name>:<quant>`). A model of its own that's called the same stays: the copy loaded
/// has to be the other's.
fn unsloth_repeated(status: &Value, list: &Value, models: &[String]) -> Vec<String> {
    let served = unsloth_lookalikes(status, models)
        .into_iter()
        .filter(|(name, model)| {
            unsloth_serving(status, model, unsloth_copy(list, model).as_ref()).is_some_and(
                |serving| {
                    let rest = serving.name.strip_prefix(name);
                    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
                },
            )
        })
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect::<Vec<_>>();
    models
        .iter()
        .filter(|model| {
            let model = model.to_ascii_lowercase();
            served.iter().any(|name| {
                model
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
            })
        })
        .cloned()
        .collect()
}

impl Chat for LocalServer {
    /// One call. Errs when the server refuses it (no model loaded under that name, say); a call
    /// the server drops comes back with text None and the error logged, and is sent again.
    async fn chat(&mut self, request: ChatRequest<'_>) -> Result<ChatResult> {
        let mut params = json!({"max_tokens": request.max_tokens});
        if request.reply == ReplyFormat::Lines {
            params["response_format"] = json!({"type": "json_schema", "json_schema": {
                "name": "translations", "strict": true, "schema": lines_schema(&request),
            }});
        }
        if let Some(effort) = request.effort {
            params["reasoning_effort"] = json!(effort);
        }
        let mut log = CallLog::new(&request, params.clone());
        log.provider = Some(self.provider.to_owned());
        let model = request
            .model
            .strip_prefix(self.provider)
            .and_then(|key| key.strip_prefix('/'))
            .unwrap_or(request.model);
        let model = self.answers_to(model).await?;
        let mut body = json!({"model": model, "messages": Wire::Chat.messages(request.messages)});
        for (name, value) in params.as_object().expect("params is an object") {
            body[name] = value.clone();
        }
        let mut http = self.http.post(&self.chat_url).json(&body);
        if let Some(key) = &self.key {
            http = http.bearer_auth(key);
        }
        let started = Instant::now();
        let response = match http.send().await {
            Ok(response) => response,
            Err(transport) => {
                log.error = Some(unreached(self.kind.name(), transport));
                log.seconds = Some(seconds(started));
                return Ok(ChatResult { text: None, log });
            }
        };
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        log.seconds = Some(seconds(started));
        let data: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            let message = data["error"]["message"]
                .as_str()
                .or(data["error"].as_str())
                .map_or_else(|| text.chars().take(200).collect(), str::to_owned);
            bail!("{} {status}: {message}", self.kind.name());
        }
        read_reply(&mut log, &data);
        log.cost_usd = Some(0.0);
        Ok(ChatResult {
            text: log.output.clone(),
            log,
        })
    }
}

/// The reply's text, from a string or from content parts.
fn content(message: &Value) -> Option<String> {
    match &message["content"] {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter(|part| part.is_object())
                .map(|part| part["text"].as_str().unwrap_or_default())
                .collect(),
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lm_studio_unloads_only_the_models_loaded_instances() {
        let list = json!({"models": [
            {"key": "qwen3.8-27b", "loaded_instances": [{"id": "qwen3.8-27b"}, {"id": "qwen3.8-27b:2"}]},
            {"key": "gemma-4-12b", "loaded_instances": []},
            {"key": "other", "loaded_instances": [{"id": "other"}]},
        ]});
        assert_eq!(
            loaded_instances(&list, "qwen3.8-27b"),
            ["qwen3.8-27b", "qwen3.8-27b:2"]
        );
        assert!(loaded_instances(&list, "gemma-4-12b").is_empty());
        // A key LM Studio no longer lists has nothing to unload, rather than an error.
        assert!(loaded_instances(&list, "gone").is_empty());
    }

    /// Unsloth Studio's local copy with the handle `handle`, in a folder of the user's.
    fn copy(handle: &str, quant: Option<&str>) -> UnslothCopy {
        UnslothCopy {
            handle: handle.to_owned(),
            quant: quant.map(str::to_owned),
            by_repo: false,
        }
    }

    #[test]
    fn unsloth_studio_serves_a_local_copy_under_a_name_of_its_own() {
        // As Unsloth Studio's `/v1/status` gave it to a key after loading LM Studio's copy: the
        // name is the folder and quant, the checkpoint the handle it was loaded by.
        let status = json!({
            "serving": ["gemma-4-E4B-it-GGUF:Q4_K_M", "unsloth/Qwen4-35B-A3B-GGUF"],
            "serving_checkpoints": ["ref:bb", "unsloth/Qwen4-35B-A3B-GGUF"],
            "serving_quants": ["Q4_K_M", "UD-Q4_K_S"],
        });
        let gemma = "lmstudio-community/gemma-4-E4B-it-GGUF";
        let checkpoint = |model: &str, copy: Option<&UnslothCopy>| {
            unsloth_serving(&status, model, copy).map(|serving| serving.checkpoint)
        };
        assert_eq!(unsloth_serving(&status, gemma, None), None);
        assert_eq!(
            unsloth_serving(&status, gemma, Some(&copy("ref:bb", None))),
            Some(Serving {
                name: "gemma-4-E4B-it-GGUF:Q4_K_M".into(),
                checkpoint: "ref:bb".into()
            })
        );
        // A model loaded by its repo is served under it.
        let qwen = "unsloth/Qwen4-35B-A3B-GGUF";
        assert_eq!(checkpoint(qwen, None).as_deref(), Some(qwen));
        // Only the quant that's loaded, of the ones a copy holds.
        let picked = |quant| copy("ref:bb", Some(quant));
        assert_eq!(
            checkpoint(&format!("{gemma}:Q4_K_M"), Some(&picked("Q4_K_M"))).as_deref(),
            Some("ref:bb")
        );
        assert_eq!(
            checkpoint(&format!("{gemma}:Q8_0"), Some(&picked("Q8_0"))),
            None
        );
        assert_eq!(
            unsloth_serving(&json!({"serving": []}), gemma, Some(&copy("ref:bb", None))),
            None
        );
    }

    #[test]
    fn unsloth_studio_serves_two_quants_of_one_copy() {
        let status = json!({
            "serving": ["gemma-GGUF:Q4_K_M", "gemma-GGUF:Q8_0"],
            "serving_checkpoints": ["ref:bb:Q4_K_M", "ref:bb:Q8_0"],
            "serving_quants": ["Q4_K_M", "Q8_0"],
        });
        assert_eq!(
            unsloth_serving(
                &status,
                "google/gemma-GGUF:Q8_0",
                Some(&copy("ref:bb", Some("Q8_0")))
            )
            .map(|serving| serving.checkpoint)
            .as_deref(),
            Some("ref:bb:Q8_0")
        );
    }

    #[test]
    fn unsloth_studio_loads_a_model_by_its_complete_local_copy() {
        // Rows as Unsloth Studio's `/api/models/local` gives them to a key: paths as handles, and
        // its own download cache's copies by their repo.
        let list = json!({"models": [
            {"id": "lmstudio-community/gemma-4-E4B-it-GGUF", "source": "hf_cache", "model_id": "lmstudio-community/gemma-4-E4B-it-GGUF", "model_format": "gguf", "partial": true},
            {"id": "ref:bb", "source": "lmstudio", "model_id": "lmstudio-community/gemma-4-E4B-it-GGUF", "model_format": "gguf", "partial": false},
            {"id": "ref:cc", "source": "lmstudio", "model_id": null},
            {"id": "lmstudio-community/Qwen4-35B-A3B-GGUF", "source": "hf_cache", "model_id": "lmstudio-community/Qwen4-35B-A3B-GGUF", "model_format": "gguf"},
            {"id": "ref:ee", "source": "lmstudio", "model_id": "lmstudio-community/Qwen4-35B-A3B-GGUF", "model_format": "gguf"},
            {"id": "unsloth/Qwen4-35B-A3B-GGUF", "source": "hf_cache", "model_id": "unsloth/Qwen4-35B-A3B-GGUF", "model_format": "gguf"},
            {"id": "ref:gg", "source": "ollama", "model_id": "gemma4:31b", "model_format": "gguf"},
        ]});
        assert_eq!(
            unsloth_copy(&list, "lmstudio-community/gemma-4-e4b-it-GGUF"),
            Some(copy("ref:bb", None))
        );
        // The quant picked goes with it, since the folder can hold several.
        assert_eq!(
            unsloth_copy(&list, "lmstudio-community/gemma-4-E4B-it-GGUF:Q4_K_M"),
            Some(copy("ref:bb", Some("Q4_K_M")))
        );
        // A tag that's part of the name is no quant.
        assert_eq!(
            unsloth_copy(&list, "gemma4:31b"),
            Some(copy("ref:gg", None))
        );
        // The copy in LM Studio's folder, with its saved run settings, over the downloaded one.
        assert_eq!(
            unsloth_copy(&list, "lmstudio-community/Qwen4-35B-A3B-GGUF"),
            Some(copy("ref:ee", None))
        );
        // Only downloaded: that copy, by its repo.
        assert_eq!(
            unsloth_copy(&list, "unsloth/Qwen4-35B-A3B-GGUF"),
            Some(UnslothCopy {
                handle: "unsloth/Qwen4-35B-A3B-GGUF".into(),
                quant: None,
                by_repo: true
            })
        );
        // Nothing on this PC: Koharu doesn't let Unsloth Studio download it.
        assert_eq!(unsloth_copy(&list, "unsloth/other-GGUF"), None);
    }

    #[test]
    fn unsloth_studio_says_which_quant_is_on_the_disk() {
        let list = json!({"data": [
            {"id": "unsloth/Qwen4-35B-A3B-GGUF", "quant": "UD-Q4_K_S"},
            {"id": "unsloth/Qwen4-35B-A3B-GGUF:Q8_0", "quant": "Q8_0"},
            {"id": "unsloth/other"},
        ]});
        let quant = |model| unsloth_quant(&list, model);
        assert_eq!(
            quant("unsloth/qwen4-35b-a3b-GGUF").as_deref(),
            Some("UD-Q4_K_S")
        );
        assert_eq!(
            quant("unsloth/Qwen4-35B-A3B-GGUF:Q8_0").as_deref(),
            Some("Q8_0")
        );
        assert_eq!(quant("unsloth/Qwen4-35B-A3B-GGUF:Q2_K"), None);
        assert_eq!(quant("unsloth/other"), None);
    }

    #[test]
    fn unsloth_studio_lists_a_loaded_copy_twice() {
        let models = [
            "gemma-4-E4B-it-GGUF",
            "gemma-4-E4B-it-GGUF:Q4_K_M",
            "lmstudio-community/gemma-4-E4B-it-GGUF",
            "unsloth/Qwen4-35B-A3B-GGUF",
        ]
        .map(str::to_owned);
        let list = json!({"models": [
            {"id": "ref:bb", "source": "lmstudio", "model_id": "lmstudio-community/gemma-4-E4B-it-GGUF"},
            {"id": "ref:cc", "source": "custom", "model_id": null},
        ]});
        let status = |checkpoint: &str| {
            json!({
                "serving": ["gemma-4-E4B-it-GGUF:Q4_K_M"],
                "serving_checkpoints": [checkpoint],
                "serving_quants": ["Q4_K_M"],
            })
        };
        assert_eq!(
            unsloth_repeated(&status("ref:bb"), &list, &models),
            &models[..2]
        );
        // Another folder of the same name is a model of its own.
        assert!(unsloth_repeated(&status("ref:cc"), &list, &models).is_empty());
        assert!(unsloth_repeated(&json!({"serving": []}), &list, &models).is_empty());
    }

    /// A server on this PC that answers each path with `answer`'s status and body.
    async fn local_server(answer: fn(&str) -> (u16, &'static str)) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 8192];
                let read = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or_default();
                let (status, body) = answer(path);
                let reply = format!(
                    "HTTP/1.1 {status} Answer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        format!("http://{address}/v1")
    }

    #[tokio::test]
    async fn a_server_is_told_by_what_it_answers() {
        let kind = async |answer| {
            let base = local_server(answer).await;
            LocalServer::open_ai_compatible(&base, None)
                .await
                .unwrap()
                .kind()
        };
        // LM Studio answers a path it doesn't have with 200.
        assert_eq!(
            kind(|_| (200, r#"{"error":"Unexpected endpoint or method."}"#)).await,
            LocalKind::OpenAiCompatible
        );
        assert_eq!(
            kind(|path| match path {
                "/v1/status" => (200, r#"{"serving":[]}"#),
                _ => (404, ""),
            })
            .await,
            LocalKind::Unsloth
        );
        assert_eq!(
            kind(|path| match path {
                "/api/ps" => (200, r#"{"models":[]}"#),
                _ => (404, ""),
            })
            .await,
            LocalKind::Ollama
        );
    }

    #[tokio::test]
    async fn unsloth_studio_takes_chat_under_v1_whatever_the_address() {
        let base = local_server(|path| match path {
            "/v1/status" => (200, r#"{"serving":[]}"#),
            _ => (404, ""),
        })
        .await;
        let root = base.strip_suffix("/v1").unwrap();
        for address in [&base, root, &format!("{root}/")] {
            let server = LocalServer::open_ai_compatible(address, None)
                .await
                .unwrap();
            assert_eq!(server.chat_url, format!("{base}/chat/completions"));
        }
    }

    #[tokio::test]
    async fn unsloth_studio_is_called_by_the_name_it_serves() {
        let base = local_server(|path| match path {
            "/v1/status" => (
                200,
                r#"{"serving":["b-GGUF:Q4_K_M"],"serving_checkpoints":["ref:bb"],"serving_quants":["Q4_K_M"]}"#,
            ),
            "/api/models/local" => (
                200,
                r#"{"models":[{"id":"ref:bb","source":"lmstudio","model_id":"a/b-GGUF"}]}"#,
            ),
            _ => (404, ""),
        })
        .await;
        let server = LocalServer::open_ai_compatible(&base, None).await.unwrap();
        assert_eq!(
            server.answers_to("a/b-GGUF").await.unwrap(),
            "b-GGUF:Q4_K_M"
        );
        // Not loaded: its own name.
        assert_eq!(server.answers_to("a/c-GGUF").await.unwrap(), "a/c-GGUF");
    }

    #[tokio::test]
    async fn unsloth_studio_fails_a_load_after_answering_200() {
        let base = local_server(|path| match path {
            "/v1/status" => (200, r#"{"serving":[]}"#),
            "/api/models/local" => (
                200,
                r#"{"models":[{"id":"ref:bb","source":"lmstudio","model_id":"a/b-GGUF"}]}"#,
            ),
            "/v1/load" => (
                200,
                r#"  {"_deferred_error":{"status_code":507,"detail":"Not enough GPU memory"}}"#,
            ),
            _ => (404, ""),
        })
        .await;
        let server = LocalServer::open_ai_compatible(&base, None).await.unwrap();
        let error = server.load("a/b-GGUF", None).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "Unsloth Studio 507: Not enough GPU memory"
        );
    }

    #[tokio::test]
    async fn unsloth_studios_list_failing_isnt_not_loaded() {
        let base = local_server(|path| match path {
            "/v1/status" => (200, r#"{"serving":["b-GGUF:Q4_K_M"]}"#),
            _ => (500, r#"{"detail":"scan failed"}"#),
        })
        .await;
        let server = LocalServer::open_ai_compatible(&base, None).await.unwrap();
        assert!(server.state("a/b-GGUF").await.is_err());
    }

    /// A model as OpenRouter's list had it on 2026-11-19, with `reasoning` as given.
    fn listed(id: &str, reasoning: Value) -> Value {
        json!({
            "id": id,
            "pricing": {"prompt": "0.000001", "completion": "0.000005"},
            "supported_parameters": ["reasoning", "max_tokens"],
            "reasoning": reasoning,
        })
    }

    #[test]
    fn reasoning_turns_off_only_where_openrouter_lists_none_among_the_efforts() {
        let haiku = listed(
            "anthropic/claude-haiku-5.5",
            json!({"mandatory": false, "supported_efforts": ["max", "xhigh", "high", "medium", "low", "none"]}),
        );
        let sonnet = listed(
            "anthropic/claude-sonnet-5.5",
            json!({"mandatory": true, "supported_efforts": ["max", "xhigh", "high", "medium", "low"]}),
        );
        let gemma = listed(
            "google/gemma-4-31b-it",
            json!({"mandatory": false, "default_enabled": false}),
        );
        let turns_off = |listed: &Value| ModelInfo::from_openrouter(listed).unwrap().turns_off;
        assert!(turns_off(&haiku));
        assert!(!turns_off(&sonnet));
        assert!(!turns_off(&gemma));
        assert!(!turns_off(&listed("x/no-reasoning", Value::Null)));
    }

    #[test]
    fn a_providers_model_id_matches_openrouters_but_for_punctuation_and_date() {
        assert_eq!(loose("claude-sonnet-5-5"), loose("claude-sonnet-5.5"));
        assert_eq!(
            loose("claude-sonnet-4-5-20250929"),
            loose("claude-sonnet-4.5")
        );
        assert_eq!(loose("gpt-4o-2024-08-06"), loose("gpt-4o"));
        assert_eq!(loose("MiniMax-M2"), loose("minimax-m2"));
        assert_ne!(loose("gpt-5"), loose("gpt-5-mini"));
    }

    #[test]
    fn a_page_goes_after_the_text_as_each_api_takes_an_image() {
        let mut message = Message::new("user", "Lines");
        message.images.push(crate::contract::PageImage {
            page: 3,
            width: 1,
            height: 1,
            base64: "AAAA".into(),
        });
        let plain = Message::new("system", "Rules");
        let messages = [plain, message];
        let chat = Wire::Chat.messages(&messages);
        assert_eq!(chat[0], json!({"role": "system", "content": "Rules"}));
        assert_eq!(
            chat[1]["content"][0],
            json!({"type": "text", "text": "Lines"})
        );
        assert_eq!(
            chat[1]["content"][1]["image_url"]["url"],
            "data:image/jpeg;base64,AAAA"
        );
        let anthropic = Wire::Messages.messages(&messages);
        assert_eq!(anthropic[1]["content"][1]["source"]["data"], "AAAA");
        let responses = Wire::Responses.messages(&messages);
        assert_eq!(responses[1]["content"][0]["type"], "input_text");
        assert_eq!(responses[1]["content"][1]["type"], "input_image");
        assert_eq!(
            estimate_message_tokens(&messages[1..]),
            estimate_message_tokens(&[Message::new("user", "Lines")]) + PAGE_IMAGE_TOKENS
        );
    }

    #[test]
    fn openrouter_says_which_models_read_images() {
        let mut vision = listed("google/gemma-4-31b-it", Value::Null);
        vision["architecture"] = json!({"input_modalities": ["text", "image"]});
        let mut text = listed("deepseek/deepseek-v4", Value::Null);
        text["architecture"] = json!({"input_modalities": ["text"]});
        let reads = |listed: &Value| ModelInfo::from_openrouter(listed).unwrap().reads_images();
        assert!(reads(&vision).reads);
        assert_eq!(
            reads(&text).reason.as_deref(),
            Some("OpenRouter lists only text input for this model.")
        );
        assert!(!reads(&listed("x/unlisted", Value::Null)).reads);
    }

    #[tokio::test]
    async fn a_hosted_model_openrouter_cant_price_runs_unpriced() {
        let mut gemini = Hosted::new(Source::Gemini, Some("key".into()), Budget::new(1.0)).unwrap();
        gemini.prices.models = Some(
            [listed("google/gemini-3.8-flash", Value::Null)]
                .iter()
                .filter_map(ModelInfo::from_openrouter)
                .map(|info| (info.model.clone(), info))
                .collect(),
        );

        let priced = gemini.model_info("gemini/gemini-3.8-flash").await;
        assert_eq!(priced.unpriced, None);
        assert!(priced.cost(1_000, 0) > 0.0);

        let unlisted = gemini.model_info("gemini/gemini-flash-latest").await;
        assert_eq!(unlisted.model, "gemini/gemini-flash-latest");
        assert_eq!(unlisted.cost(1_000, 1_000), 0.0);
        let warning = unlisted.unpriced.unwrap();
        assert!(warning.starts_with("OpenRouter's price list has no gemini-flash-latest"));
        assert!(warning.ends_with("in Gemini's console."));

        // Gemma is free on Google's API, so it's priced at 0, not unpriced.
        assert_eq!(
            gemini.model_info("gemini/gemma-4-31b-it").await.unpriced,
            None
        );
    }

    #[test]
    fn reasoning_turned_off_gets_no_room_in_the_budget() {
        let info = ModelInfo::from_openrouter(&listed("x/thinker", Value::Null)).unwrap();
        assert_eq!(info.with_reasoning(100, None), 200);
        assert_eq!(info.with_reasoning(100, Some("high")), 200);
        assert_eq!(info.with_reasoning(100, Some(OFF)), 100);
    }
}
