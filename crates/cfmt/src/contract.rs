//! The output contract for Send, ported word for word from the prototype's `cfmt.contract`:
//! translations keyed by line ID.
//!
//! A call sends numbered lines and must get back one JSON object mapping each line ID to its text.
//! Missing, merged, empty or extra IDs are failures, not a best effort. The validator finds them,
//! the retry asks again for just the failed lines, and anything that still fails, but for English
//! that holds Japanese, is left out of the output. Nothing is guessed or filled in.
//!
//! Retry policy:
//! - A reply that isn't valid JSON is salvaged where whole `"ID": "text"` pairs can be recovered (a
//!   reply cut off at max_tokens, say). A call that asks for one line and gets back a bare JSON
//!   string is salvaged as that line, since it can't be any other.
//! - Failed lines (missing, blank, not a string, or given twice with different text) are asked for
//!   again in the same conversation, so the model keeps its context. Up to [`MAX_ATTEMPTS`] calls.
//! - Extra IDs are dropped and logged. They never trigger a retry on their own.
//! - A line whose English still holds Japanese is asked for again too, while the model has the
//!   chapter in context. Unlike the other failures it isn't left out once the attempts run out: the
//!   last English it got is kept, as it is, for the check after Write to flag, so asking again never
//!   costs the user a line. For the same reason, a call that errors while every line it asks for
//!   has such English already ends the asking instead of the run. The prototype accepts such a
//!   line at once; this is the fork's own.
//! - A call that fails outright (network, provider error) is sent again unchanged.
//!
//! Line IDs are short (`<page>-<n>`, n counting the page's lines from 1) rather than Koharu's
//! 36-character entity IDs: cheaper, and harder to mistype. They're mapped back before anything is
//! saved. The prototype's review pass isn't ported: Send has none.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    future::Future,
    sync::LazyLock,
};

use anyhow::Result;
use regex::Regex;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{MapAccess, SeqAccess, Visitor},
    ser::SerializeMap,
};

use crate::{
    after_write::japanese_left,
    runs::{CallLog, RunLog},
};

/// The first call plus two retries.
pub const MAX_ATTEMPTS: u32 = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub block_id: String,
    pub page: u32,
    /// The source as Koharu holds it. Koharu keeps no furigana apart from the text, so a reading
    /// typed in 《》 is already in it, as the prototype's `with_furigana` put it.
    pub text: String,
    /// Shown after the ID in parentheses, `[3-1] (thought, Wim) …`, but not part of the line.
    pub tag: Option<String>,
}

pub fn render_lines(lines: &[Line]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut page = None;
    for line in lines {
        if page != Some(line.page) {
            if !out.is_empty() {
                out.push(String::new());
            }
            out.push(format!("Page {}", line.page));
            page = Some(line.page);
        }
        let tag = line
            .tag
            .as_ref()
            .map(|tag| format!("({tag}) "))
            .unwrap_or_default();
        out.push(format!("[{}] {tag}{}", line.id, line.text));
    }
    out.join("\n")
}

/// Rough size of a reply: English runs about 0.8 tokens per Japanese character, plus the key and
/// JSON punctuation on every line.
pub fn expected_output_tokens(lines: &[Line]) -> u64 {
    lines
        .iter()
        .map(|line| (0.8 * line.text.chars().count() as f64) as u64 + 10)
        .sum()
}

pub fn max_tokens_for(lines: &[Line]) -> u64 {
    1024.max(3 * expected_output_tokens(lines))
}

/// The prototype's `Send.reasoning_room`: added to every call's `max_tokens`, so a
/// model that thinks first still has room for its reply. Only what's used is paid for.
pub const REASONING_ROOM: u64 = 32_000;

// --- parsing and validation ---------------------------------------------------------------

/// A JSON value with every object's pairs in order and duplicate keys kept, so the validator can
/// see them: the prototype's `object_pairs_hook`. Plain parsing would keep only the last one.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;

        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = Json;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("any JSON value")
            }

            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }

            fn visit_bool<E>(self, value: bool) -> Result<Json, E> {
                Ok(Json::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Json, E> {
                Ok(Json::Number(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Json, E> {
                Ok(Json::Number(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Json, E> {
                Ok(serde_json::Number::from_f64(value).map_or(Json::Null, Json::Number))
            }

            fn visit_str<E>(self, value: &str) -> Result<Json, E> {
                Ok(Json::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Json, E> {
                Ok(Json::String(value))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Json::Array(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut pairs = Vec::new();
                while let Some(pair) = map.next_entry()? {
                    pairs.push(pair);
                }
                Ok(Json::Object(pairs))
            }
        }

        deserializer.deserialize_any(JsonVisitor)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum Parse {
    Ok,
    /// Not valid JSON, but whole pairs were recovered.
    Salvaged,
    Failed,
}

pub type Pairs = Vec<(String, Json)>;

static STRING_PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""((?:[^"\\]|\\.)*)"\s*:\s*("(?:[^"\\]|\\.)*")"#).unwrap());
static OBJECT_PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""((?:[^"\\]|\\.)*)"\s*:\s*(\{(?:[^{}"]|"(?:[^"\\]|\\.)*")*\})"#).unwrap()
});
static LINE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+-\d+\n?$").unwrap());

/// Python's `str.isspace`, which `str.strip()` strips: Unicode's White_Space, plus the four
/// information separators.
fn py_space(character: char) -> bool {
    character.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&character)
}

fn py_strip(text: &str) -> &str {
    text.trim_matches(py_space)
}

/// A reply's body without the Markdown fence some models put around it.
fn unfenced(body: &str) -> &str {
    if !body.starts_with("```") {
        return body;
    }
    let body = body.split_once('\n').map_or("", |(_, rest)| rest);
    body.rsplit_once("```").map_or(body, |(before, _)| before)
}

/// (parse, key-value pairs in order). Duplicate keys are kept, so the validator can see them.
pub fn parse_reply(text: Option<&str>) -> (Parse, Pairs) {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return (Parse::Failed, Vec::new());
    };
    let body = unfenced(py_strip(text));
    let Some(start) = body.find('{') else {
        return (Parse::Failed, Vec::new());
    };
    if let Some(end) = body.rfind('}').filter(|end| *end > start)
        && let Ok(Json::Object(mut pairs)) = serde_json::from_str::<Json>(&body[start..=end])
    {
        // Unwrap {"translations": {...}}: a single key holding the object asked for. Not a line ID
        // holding an object, which is a review edit naming its error.
        if let [(key, Json::Object(_))] = pairs.as_slice()
            && !LINE_ID.is_match(normalise_id(key))
        {
            let Some((_, Json::Object(inner))) = pairs.pop() else {
                unreachable!()
            };
            pairs = inner;
        }
        return (Parse::Ok, pairs);
    }
    // Salvage whole "ID": "text" pairs, and whole "ID": {...} objects.
    let original = &body[start..];
    let mut rest = original.to_owned();
    let mut found: Vec<(usize, String, Json)> = Vec::new();
    for captures in OBJECT_PAIR.captures_iter(original) {
        let (whole, key, value) = (&captures[0], &captures[1], &captures[2]);
        let Ok(value) = serde_json::from_str::<Json>(value) else {
            continue;
        };
        let range = captures.get(0).unwrap().range();
        found.push((range.start, key.to_owned(), value));
        // So its pairs aren't read again.
        rest.replace_range(range, &" ".repeat(whole.len()));
    }
    for captures in STRING_PAIR.captures_iter(&rest) {
        let Ok(value) = serde_json::from_str::<String>(&captures[2]) else {
            continue;
        };
        found.push((
            captures.get(0).unwrap().start(),
            captures[1].to_owned(),
            Json::String(value),
        ));
    }
    found.sort_by_key(|(position, _, _)| *position);
    let pairs = found
        .into_iter()
        .filter_map(|(_, key, value)| {
            let key = serde_json::from_str::<String>(&format!("\"{key}\"")).ok()?;
            Some((key, value))
        })
        .collect::<Pairs>();
    let parse = if pairs.is_empty() {
        Parse::Failed
    } else {
        Parse::Salvaged
    };
    (parse, pairs)
}

/// [`parse_reply`] for a call that asked for `lines`. A call asking for one line may get back a bare
/// JSON string with no ID. It can only be that line, so it's salvaged as that line. Prose with no
/// quotes around it still fails.
pub fn parse_reply_for(lines: &[Line], text: Option<&str>) -> (Parse, Pairs) {
    let (parse, pairs) = parse_reply(text);
    if parse == Parse::Failed
        && let [line] = lines
        && let Some(text) = text.filter(|text| !text.is_empty())
    {
        let body = py_strip(unfenced(py_strip(text)));
        if body.starts_with('"')
            && let Ok(value) = serde_json::from_str::<String>(body)
        {
            return (
                Parse::Salvaged,
                vec![(line.id.clone(), Json::String(value))],
            );
        }
    }
    (parse, pairs)
}

fn normalise_id(key: &str) -> &str {
    py_strip(py_strip(key).trim_matches(['[', ']']))
}

/// How one reply measured up to the contract. The prototype's `Validation`, field for field, plus
/// `japanese`, which is the fork's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Validation {
    pub parse: Parse,
    #[specta(type = f64)]
    pub expected: usize,
    #[specta(type = f64)]
    pub accepted: usize,
    pub missing: Vec<String>,
    /// Blank text for a line that isn't blank.
    pub empty: Vec<String>,
    /// A value that isn't a string.
    pub invalid: Vec<String>,
    /// Given twice with different text.
    pub duplicate: Vec<String>,
    /// English that still holds Japanese, by the check after Write's rule.
    pub japanese: Vec<String>,
    /// IDs nobody asked for; dropped.
    pub extra: Vec<String>,
    /// Review edits naming no error; Send has no review, so it's always empty.
    pub unnamed: Vec<String>,
}

impl Validation {
    pub fn failed(&self) -> usize {
        self.missing.len()
            + self.empty.len()
            + self.invalid.len()
            + self.duplicate.len()
            + self.japanese.len()
            + self.unnamed.len()
    }
}

/// (accepted line ID to text, line ID to English that still holds Japanese, Validation) for one
/// reply against the lines it asked for. The second is what such a line keeps if no attempt does
/// better.
pub fn validate(
    lines: &[Line],
    parse: Parse,
    pairs: &Pairs,
) -> (
    BTreeMap<String, String>,
    BTreeMap<String, String>,
    Validation,
) {
    let wanted = lines
        .iter()
        .map(|line| line.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut seen: BTreeMap<&str, Vec<&Json>> = BTreeMap::new();
    let mut extra = Vec::new();
    for (key, value) in pairs {
        let line_id = normalise_id(key);
        if let Some(&line_id) = wanted.get(line_id) {
            seen.entry(line_id).or_default().push(value);
        } else {
            extra.push(key.clone());
        }
    }
    let (mut accepted, mut held) = (BTreeMap::new(), BTreeMap::new());
    let (mut missing, mut empty, mut invalid, mut duplicate) = (vec![], vec![], vec![], vec![]);
    let mut japanese = vec![];
    for line in lines {
        match seen.get(line.id.as_str()).map(Vec::as_slice) {
            None | Some([]) => missing.push(line.id.clone()),
            Some(values @ [first, ..]) if values.iter().any(|value| value != first) => {
                duplicate.push(line.id.clone());
            }
            Some([Json::String(text), ..]) => {
                let text = py_strip(text);
                if text.is_empty() && !py_strip(&line.text).is_empty() {
                    empty.push(line.id.clone());
                } else if japanese_left(&line.text, text).is_some() {
                    japanese.push(line.id.clone());
                    held.insert(line.id.clone(), text.to_owned());
                } else {
                    accepted.insert(line.id.clone(), text.to_owned());
                }
            }
            Some(_) => invalid.push(line.id.clone()),
        }
    }
    let validation = Validation {
        parse,
        expected: lines.len(),
        accepted: accepted.len(),
        missing,
        empty,
        invalid,
        duplicate,
        japanese,
        extra,
        unnamed: Vec::new(),
    };
    (accepted, held, validation)
}

pub fn describe_problems(validation: &Validation) -> String {
    let mut parts = Vec::new();
    if validation.parse == Parse::Failed {
        parts.push("the reply wasn't a JSON object".to_owned());
    }
    for (name, ids) in [
        ("missing", &validation.missing),
        ("blank", &validation.empty),
        ("not text", &validation.invalid),
        ("given twice", &validation.duplicate),
        ("Japanese left in the English", &validation.japanese),
        ("IDs that don't exist", &validation.extra),
    ] {
        if !ids.is_empty() {
            let shown = ids.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
            let more = if ids.len() > 12 {
                format!(" and {} more", ids.len() - 12)
            } else {
                String::new()
            };
            parts.push(format!("{name}: {shown}{more}"));
        }
    }
    if parts.is_empty() {
        "no usable lines".to_owned()
    } else {
        parts.join("; ")
    }
}

// --- one pass under the contract -------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    /// Images that go after the text. Only an ask's first message has any: its pages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<PageImage>,
}

impl Message {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_owned(),
            content: content.into(),
            images: Vec::new(),
        }
    }
}

/// The longer side a page is scaled down to before it goes out, as upstream's translator scales its
/// page: the image is there for the scene, which needs no more, and every provider takes it.
pub const PAGE_IMAGE_SIDE: u32 = 1280;
/// Upstream's translator's JPEG quality.
const PAGE_IMAGE_QUALITY: u8 = 88;

/// A page's image as a call sends it: a JPEG at most [`PAGE_IMAGE_SIDE`] on its longer side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageImage {
    pub page: u32,
    pub width: u32,
    pub height: u32,
    /// The JPEG in base64. A run log keeps only which page went and its size: the page is the
    /// chapter's own image, and its few hundred kilobytes again in every call's log only take room.
    #[serde(skip)]
    pub base64: String,
}

impl PageImage {
    /// Page `page`'s image from its file's bytes, scaled down and made a JPEG.
    pub fn new(page: u32, bytes: &[u8]) -> Result<Self> {
        use anyhow::Context as _;
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use image::ImageEncoder as _;

        let decoded = image::load_from_memory(bytes)
            .with_context(|| format!("page {page}'s image couldn't be read"))?;
        let scaled = if decoded.width().max(decoded.height()) > PAGE_IMAGE_SIDE {
            decoded.resize(
                PAGE_IMAGE_SIDE,
                PAGE_IMAGE_SIDE,
                image::imageops::FilterType::Lanczos3,
            )
        } else {
            decoded
        };
        let rgb = scaled.to_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, PAGE_IMAGE_QUALITY)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .with_context(|| format!("page {page}'s image couldn't be made a JPEG"))?;
        Ok(Self {
            page,
            width: rgb.width(),
            height: rgb.height(),
            base64: STANDARD.encode(jpeg),
        })
    }

    pub fn data_url(&self) -> String {
        format!("data:image/jpeg;base64,{}", self.base64)
    }
}

/// A versioned prompt. Its version is bumped whenever its text changes, and the run log records
/// the version and a hash of the text, so runs on different prompts are never mistaken for each other.
#[derive(Debug)]
pub struct Prompt {
    pub id: &'static str,
    pub version: &'static str,
    pub system: &'static str,
    /// The follow-up asking again for lines that failed the contract: `{problems}` and `{lines}`.
    pub repair: &'static str,
}

impl Prompt {
    /// The prototype's `Prompt.sha`: the first 12 hex digits of SHA-256 over the system text and the
    /// repair template.
    pub fn sha(&self) -> String {
        use sha2::{Digest as _, Sha256};
        let digest = Sha256::digest(format!("{}\n\0\n{}", self.system, self.repair));
        digest
            .iter()
            .take(6)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// `repair` filled in, as Python's `str.format` fills it.
    pub fn repair(&self, problems: &str, lines: &str) -> String {
        let (head, rest) = self
            .repair
            .split_once("{problems}")
            .expect("{problems} in the repair");
        let (middle, tail) = rest.split_once("{lines}").expect("{lines} in the repair");
        format!("{head}{problems}{middle}{lines}{tail}")
    }

    /// A call's first messages. A prompt with no system text sends no system message.
    pub fn opening(&self, user: &str) -> Vec<Message> {
        let system = (!self.system.is_empty()).then(|| Message::new("system", self.system));
        system
            .into_iter()
            .chain([Message::new("user", user)])
            .collect()
    }
}

/// What a call covers: the chapter, its pages and each line's block. Kept in this order, as the
/// prototype's dict keeps it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CallInputs {
    pub series: String,
    pub chapter: String,
    pub pages: Vec<u32>,
    #[serde(serialize_with = "pairs_as_map")]
    pub lines: Vec<(String, String)>,
}

fn pairs_as_map<S: Serializer>(
    pairs: &[(String, String)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(Some(pairs.len()))?;
    for (key, value) in pairs {
        map.serialize_entry(key, value)?;
    }
    map.end()
}

/// What a call's reply must be, so a client asks for its JSON mode only where the reply is JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyFormat {
    /// A JSON object from each of the call's line IDs to its English: a Send's.
    Lines,
    /// Prose, as in a chat: an ask's (`crate::ask`).
    Text,
}

pub struct ChatRequest<'a> {
    pub model: &'a str,
    /// The reasoning effort to send; None sends none, so the model reasons at its own default.
    pub effort: Option<&'a str>,
    pub messages: &'a [Message],
    pub prompt: &'a Prompt,
    pub stage: &'a str,
    pub attempt: u32,
    pub expected_output_tokens: u64,
    pub max_tokens: u64,
    pub reply: ReplyFormat,
    pub inputs: CallInputs,
}

/// `text` is None when the call failed after its retries; the log says why. Errors retrying can't
/// fix (a bad key, no credit, the budget) are the `Err` of [`Chat::chat`] instead.
pub struct ChatResult {
    pub text: Option<String>,
    pub log: CallLog,
}

pub trait Chat {
    fn chat(&mut self, request: ChatRequest<'_>)
    -> impl Future<Output = Result<ChatResult>> + Send;
}

/// Runs one pass: ask, validate, then ask again for just the failed lines, up to [`MAX_ATTEMPTS`]
/// calls. Returns block ID to translation for the lines that passed, and for those whose English
/// still held Japanese at the end, that English; the rest are left out. Every call goes to `model`
/// at `effort`.
pub async fn translate_lines(
    client: &mut impl Chat,
    (model, effort): (&str, Option<&str>),
    prompt: &Prompt,
    lines: &[Line],
    user: &str,
    (series, chapter, pages): (&str, &str, &[u32]),
    run_log: &mut RunLog<'_>,
) -> Result<BTreeMap<String, String>> {
    let stage = "translate";
    let mut messages = prompt.opening(user);
    let mut pending = lines.to_vec();
    let mut done = BTreeMap::new();
    // The latest English that still held Japanese, for each line no attempt has fixed yet.
    let mut held_back = BTreeMap::new();
    for attempt in 1..=MAX_ATTEMPTS {
        let inputs = CallInputs {
            series: series.to_owned(),
            chapter: chapter.to_owned(),
            pages: pages.to_vec(),
            lines: pending
                .iter()
                .map(|line| (line.id.clone(), line.block_id.clone()))
                .collect(),
        };
        let result = client
            .chat(ChatRequest {
                model,
                effort,
                messages: &messages,
                prompt,
                stage,
                attempt,
                expected_output_tokens: expected_output_tokens(&pending),
                max_tokens: max_tokens_for(&pending) + REASONING_ROOM,
                reply: ReplyFormat::Lines,
                inputs,
            })
            .await;
        let result = match result {
            Ok(result) => result,
            // Every line still asked for has English already, if with Japanese left in, so an error
            // retrying can't fix (the budget, most likely, as a retry resends the whole chapter)
            // ends the asking with that English rather than costing the run every line.
            Err(_) if pending.iter().all(|line| held_back.contains_key(&line.id)) => break,
            Err(error) => return Err(error),
        };
        let (parse, pairs) = parse_reply_for(&pending, result.text.as_deref());
        let (accepted, held, validation) = validate(&pending, parse, &pairs);
        let mut log = result.log;
        log.validation = Some(validation.clone());
        run_log.add(log)?;
        pending.retain(|line| !accepted.contains_key(&line.id));
        held_back.extend(held);
        done.extend(accepted);
        if pending.is_empty() {
            break;
        }
        if let Some(text) = result.text {
            messages.push(Message::new("assistant", text));
            messages.push(Message::new(
                "user",
                prompt.repair(&describe_problems(&validation), &render_lines(&pending)),
            ));
        }
    }
    Ok(lines
        .iter()
        .filter_map(|line| {
            let text = done.get(&line.id).or_else(|| held_back.get(&line.id))?;
            Some((line.block_id.clone(), text.clone()))
        })
        .collect())
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(value) => serializer.serialize_bool(*value),
            Self::Number(value) => value.serialize(serializer),
            Self::String(value) => serializer.serialize_str(value),
            Self::Array(items) => items.serialize(serializer),
            Self::Object(pairs) => {
                let mut map = serializer.serialize_map(Some(pairs.len()))?;
                for (key, value) in pairs {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::send::{PROMPTS, tests::Replies};

    fn line(id: &str, text: &str) -> Line {
        Line {
            id: id.to_owned(),
            block_id: format!("block {id}"),
            page: 1,
            text: text.to_owned(),
            tag: None,
        }
    }

    fn replies(texts: &[&str]) -> Vec<Result<String>> {
        texts.iter().map(|text| Ok(text.to_string())).collect()
    }

    /// One pass over `lines` against `replies`: its output, and each call's log as saved.
    async fn pass(
        lines: &[Line],
        replies: Vec<Result<String>>,
    ) -> (Result<BTreeMap<String, String>>, Vec<CallLog>) {
        let saved = Mutex::new(Vec::new());
        let mut run_log = RunLog::new(|log| {
            saved.lock().unwrap().push(log.clone());
            Ok(())
        });
        let mut model = Replies(replies.into(), 0);
        let out = translate_lines(
            &mut model,
            ("model", None),
            &PROMPTS[0],
            lines,
            "the chapter",
            ("test", "ch01", &[1]),
            &mut run_log,
        )
        .await;
        let failed = run_log
            .records
            .iter()
            .map(|record| record.failed_ids)
            .collect::<Vec<_>>();
        drop(run_log);
        let saved = saved.into_inner().unwrap();
        // The run's summary counts a line left with Japanese as failed, as its call log does.
        assert_eq!(
            failed,
            saved
                .iter()
                .map(|log| log.validation.as_ref().map(|v| v.failed() as u32))
                .collect::<Vec<_>>()
        );
        (out, saved)
    }

    #[tokio::test]
    async fn english_that_still_holds_japanese_is_asked_for_again_and_kept_once_fixed() {
        let lines = [line("1-1", "はい"), line("1-2", "トモ！")];
        let (out, calls) = pass(
            &lines,
            replies(&[r#"{"1-1": "Yes", "1-2": "トモ!"}"#, r#"{"1-2": "Tomo!"}"#]),
        )
        .await;
        assert_eq!(
            out.unwrap(),
            BTreeMap::from([
                ("block 1-1".to_owned(), "Yes".to_owned()),
                ("block 1-2".to_owned(), "Tomo!".to_owned()),
            ])
        );
        assert_eq!(calls.len(), 2);
        // The run log names the line asked for again, and why.
        let first = calls[0].validation.as_ref().unwrap();
        assert_eq!(first.japanese, ["1-2"]);
        assert_eq!((first.accepted, first.failed()), (1, 1));
        let repair = &calls[1].messages.last().unwrap().content;
        assert!(repair.contains("(Japanese left in the English: 1-2)"));
        assert!(repair.ends_with("[1-2] トモ！"));
        assert_eq!(
            calls[1].inputs.lines,
            [("1-2".to_owned(), "block 1-2".to_owned())]
        );
        assert_eq!(calls[1].validation.as_ref().unwrap().failed(), 0);
    }

    #[tokio::test]
    async fn english_that_never_loses_its_japanese_is_kept_as_it_is() {
        let lines = [line("1-1", "トモ！")];
        // The second reply leaves the line out, and the third still holds Japanese.
        let (out, calls) = pass(
            &lines,
            replies(&[r#"{"1-1": "トモ!"}"#, "{}", r#"{"1-1": "Hey, トモ!"}"#]),
        )
        .await;
        assert_eq!(calls.len(), MAX_ATTEMPTS as usize);
        assert_eq!(
            out.unwrap(),
            BTreeMap::from([("block 1-1".to_owned(), "Hey, トモ!".to_owned())])
        );
        let kinds = calls
            .iter()
            .map(|log| {
                let validation = log.validation.as_ref().unwrap();
                (validation.japanese.clone(), validation.missing.clone())
            })
            .collect::<Vec<_>>();
        let (none, one) = (Vec::<String>::new(), vec!["1-1".to_owned()]);
        assert_eq!(
            kinds,
            [
                (one.clone(), none.clone()),
                (none.clone(), one.clone()),
                (one, none),
            ]
        );

        // A later attempt that leaves the line out doesn't cost it the English it had.
        let (out, _) = pass(&lines, replies(&[r#"{"1-1": "トモ!"}"#, "{}", "{}"])).await;
        assert_eq!(
            out.unwrap(),
            BTreeMap::from([("block 1-1".to_owned(), "トモ!".to_owned())])
        );
    }

    #[tokio::test]
    async fn an_error_asking_again_only_for_japanese_keeps_the_english_it_had() {
        let lines = [line("1-1", "はい"), line("1-2", "トモ！")];
        let budget = || Err(crate::llm::BudgetExceeded("over the cap".into()).into());
        let mut asked = replies(&[r#"{"1-1": "Yes", "1-2": "トモ!"}"#]);
        asked.push(budget());
        let (out, calls) = pass(&lines, asked).await;
        assert_eq!(
            out.unwrap(),
            BTreeMap::from([
                ("block 1-1".to_owned(), "Yes".to_owned()),
                ("block 1-2".to_owned(), "トモ!".to_owned()),
            ])
        );
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].validation.as_ref().unwrap().japanese, ["1-2"]);
        assert_eq!(
            calls[0].output.as_deref(),
            Some(r#"{"1-1": "Yes", "1-2": "トモ!"}"#)
        );

        // A line with no English yet still fails the run.
        let mut asked = replies(&[r#"{"1-2": "トモ!"}"#]);
        asked.push(budget());
        let (out, calls) = pass(&lines, asked).await;
        assert!(out.unwrap_err().is::<crate::llm::BudgetExceeded>());
        assert_eq!(calls.len(), 1);
    }

    #[test]
    fn japanese_left_is_listed_in_reading_order() {
        let lines = [line("1-2", "はい"), line("1-10", "トモ！")];
        let (parse, pairs) = parse_reply(Some(r#"{"1-10": "トモ!", "1-2": "はい"}"#));
        let (accepted, held, validation) = validate(&lines, parse, &pairs);
        assert!(accepted.is_empty());
        assert_eq!(held.len(), 2);
        assert_eq!(validation.japanese, ["1-2", "1-10"]);
    }
}
