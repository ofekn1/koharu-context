//! Send: the whole chapter in one Claude Sonnet 5.5 call through OpenRouter, with the
//! series' characters and terms ahead of the lines and all four of the user's tags after each line's
//! ID, on prompt `send@3`. The Chapter tab can pick another model, on
//! OpenRouter or on this PC. A port of the prototype's `send` variant
//! (`cfmt.eval.variants.Send`), `cfmt.send` and the `stage1` variant, word for word:
//! `tests/send_parity.rs` checks the prompt against the prototype's character for character.
//!
//! Of `series.json`, Send reads the characters and terms, and of their English only `english`: not
//! a term's category. It sends the ones the Chapter tab picks, by default those
//! that come up in the chapter and the pinned ones, and the run file lists the ones it sent. (The
//! prompt calls them "the series notes", as the prototype's always has.)
//!
//! A series can also send its summary, translation notes (`notes`) and style rules, never the
//! personal notes (`synopsis`). It's a switch on the series, off by default (the user's call: a rough summary or stray
//! notes would steer every line). On, Send is the prototype's `send-about-style` variant, which
//! tied `send@2` on marks and cost Sonnet about 40% less; off, it's `send`.
//!
//! With the who's who switch off, a line's tag is its type alone: the speaker, spoken to and
//! talked about stay on the lines but aren't sent, and the run file's labels leave them out. The
//! prompt says a person confirmed the tags, and hidden ones can't be checked. The harness showed
//! Sonnet keeps its score without them; a smaller model needs them,
//! so they're sent while the switch is on. Off, Send is the prototype's `send-glossary`, or
//! `send-glossary-about-style` with the series' switch on: their prompts say nothing of tags they
//! don't get. So the two switches pick one of four variants, [`VARIANTS`], each with its
//! own prompt, and each run is named after its variant so the harness scores it as what it is.
//!
//! Divergences, each because Koharu holds what the prototype's labels did:
//! - A line's ID maps to the block's text content entity, and its page is the page's place in the
//!   project, from 1. The lines are in Koharu's reading order: pages in order, then each page's
//!   text layers in layer order.
//! - A line with no Japanese isn't sent ([`ChapterBlock::goes_out`]), where the prototype sends it
//!   empty: a model makes up English for it, and Koharu's scene refuses a translation on it.
//! - Koharu keeps no furigana apart from the text, so a line's text is the source as Koharu holds it.
//! - Stage 1's run reads the scene, not Koharu 0.61.2's API, and is kept before the first Send.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use anyhow::{Result, bail};
use koharu_scene::{EntityId, Origin, Snapshot, Translation};
use serde::{Deserialize, Serialize};
use specta::Type;
use tokio_util::sync::CancellationToken;

use crate::{
    contract::{Chat, Line, Prompt, expected_output_tokens, render_lines, translate_lines},
    llm::{BudgetExceeded, Estimate, ModelInfo, estimate_message_tokens},
    runs::{BlockTranslation, ChapterTranslation, RunLog, Runs, split_ref},
    series::{self, Series},
    tags::{self, BlockType, Tags},
};

pub const VARIANT: &str = "send";
pub const STAGE1: &str = "stage1";
/// The prototype's `BASELINE_MODEL`, Send's model from the start. It stayed the default when
/// smaller models were measured (the user's call): those that passed are in the Chapter tab's picker.
pub const MODEL: &str = "anthropic/claude-sonnet-5.5";
/// The prototype's `llm.EFFORTS`: what a Send's reasoning effort can be, and [`OFF`].
pub const EFFORTS: [&str; 6] = [OFF, "low", "medium", "high", "xhigh", "max"];
/// The effort that turns reasoning off, as OpenRouter, the hosted APIs, LM Studio and Ollama
/// take it: only for a model whose source says it can stop reasoning (`ModelInfo::turns_off`,
/// `LocalServer::turns_off`). Upstream 19f487e added Off to its own reasoning menus.
pub const OFF: &str = "none";

/// Where a Send's model runs: OpenRouter, this PC through upstream Koharu's local providers (LM
/// Studio, or the OpenAI-compatible one, which is Ollama at its default address), or a hosted API
/// on the key one of upstream's providers keeps ([`crate::llm::Hosted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    OpenRouter,
    LmStudio,
    Ollama,
    Gemini,
    OpenAi,
    Claude,
    Grok,
    DeepSeek,
    MiniMax,
}

impl Source {
    /// The prefix the prototype names a model off OpenRouter by (`lmstudio/<key>`), and the run
    /// log's provider. None for OpenRouter, whose model IDs stand alone. A hosted source's is also
    /// the name upstream keeps its key under.
    pub fn prefix(self) -> Option<&'static str> {
        match self {
            Self::OpenRouter => None,
            Self::LmStudio => Some("lmstudio"),
            Self::Ollama => Some("ollama"),
            Self::Gemini => Some("gemini"),
            Self::OpenAi => Some("openai"),
            Self::Claude => Some("claude"),
            Self::Grok => Some("grok"),
            Self::DeepSeek => Some("deepseek"),
            Self::MiniMax => Some("minimax"),
        }
    }

    /// On LM Studio or Ollama, on this PC.
    pub fn local(self) -> bool {
        matches!(self, Self::LmStudio | Self::Ollama)
    }
}

/// The model a Send runs on, picked in the Chapter tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SendModel {
    pub source: Source,
    /// OpenRouter's model ID, or the local server's name for the model.
    pub model: String,
    /// The reasoning effort to send, one of [`EFFORTS`]; None sends none.
    pub effort: Option<String>,
}

/// Which models the Chapter tab's picker shows, as the user chose them from the picker's
/// *Choose models*. Only which: what a model can do is read live from its source, so a later
/// change to what Koharu reads of a model keeps these choices. Send's preselected OpenRouter
/// models start shown, and any other OpenRouter model is shown only once turned on; a model a
/// server on this PC or a hosted API lists on the user's key starts shown until turned off.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShownModels {
    /// OpenRouter models turned on beyond Send's preselected ones, by OpenRouter's ID.
    pub added: BTreeSet<String>,
    /// Models turned off, by [`SendModel::id`]: Send's preselected ones, and ones a server or the
    /// user's key lists.
    pub hidden: BTreeSet<String>,
    /// The model, with its effort, that the picker starts on in Send and Ask alike, set with its
    /// *Set as default*; None starts on Send's own. Hiding it clears it, so the picker never
    /// starts on a model it doesn't show.
    pub default: Option<SendModel>,
}

impl ShownModels {
    /// The default, while the picker shows it.
    pub fn default_model(&self) -> Option<&SendModel> {
        self.default.as_ref().filter(|model| self.shows(model))
    }

    pub fn shows(&self, model: &SendModel) -> bool {
        if self.hidden.contains(&model.id()) {
            return false;
        }
        model.source != Source::OpenRouter
            || SendModel::preselected(&model.model)
            || self.added.contains(&model.model)
    }

    /// Shows or hides `model`, whatever its effort. Hiding the default clears it.
    pub fn set(&mut self, model: &SendModel, shown: bool) {
        if !shown
            && self
                .default
                .as_ref()
                .is_some_and(|default| default.id() == model.id())
        {
            self.default = None;
        }
        if model.source == Source::OpenRouter && !SendModel::preselected(&model.model) {
            if shown {
                self.added.insert(model.model.clone());
            } else {
                self.added.remove(&model.model);
            }
        } else if shown {
            self.hidden.remove(&model.id());
        } else {
            self.hidden.insert(model.id());
        }
    }
}

/// A model the Chapter tab's picker offers.
#[derive(Clone, Debug, Serialize, Type)]
pub struct SendChoice {
    pub model: SendModel,
    pub name: String,
}

impl Default for SendModel {
    fn default() -> Self {
        Self {
            source: Source::OpenRouter,
            model: MODEL.to_owned(),
            effort: None,
        }
    }
}

impl SendModel {
    /// The model as the prototype names it, and as the run log records it: OpenRouter's ID, or
    /// `lmstudio/<key>`.
    pub fn id(&self) -> String {
        match self.source.prefix() {
            Some(prefix) => format!("{prefix}/{}", self.model),
            None => self.model.clone(),
        }
    }

    /// The run's variant, as the prototype's harness names it, so `eval --fork run` scores it:
    /// `kind` (`send`, or a re-send's) on Send's own model, `<kind>@<model>` on another, and
    /// `+<effort>` for a set effort.
    pub fn variant(&self, kind: &str) -> String {
        let mut variant = kind.to_owned();
        if self.source != Source::OpenRouter || self.model != MODEL {
            variant = format!("{variant}@{}", self.id());
        }
        if let Some(effort) = &self.effort {
            variant = format!("{variant}+{effort}");
        }
        variant
    }

    /// The models the picker offers on OpenRouter: Send's own; Gemini 4 Hydrogen, which beat it on
    /// the harness's marks (the user's call: second, not the default); then the smaller ones that
    /// passed the harness's bar. Gemini 3.8 Flash also beat Sonnet but
    /// stays out: it sometimes answered a chapter with a summary instead of the translation.
    /// Any other OpenRouter model can be turned on in the picker's *Choose models* ([`ShownModels`]).
    pub fn cloud_choices() -> Vec<SendChoice> {
        let choice = |model: &str, effort: Option<&str>, name: &str| SendChoice {
            model: Self {
                source: Source::OpenRouter,
                model: model.to_owned(),
                effort: effort.map(str::to_owned),
            },
            name: name.to_owned(),
        };
        vec![
            choice(MODEL, None, "Claude Sonnet 5.5"),
            choice("google/gemini-4-hydrogen", None, "Gemini 4 Hydrogen"),
            choice(
                "anthropic/claude-haiku-5.5",
                Some("xhigh"),
                "Claude Haiku 5.5 at xhigh",
            ),
            choice("google/gemma-4-31b-it", None, "Gemma 4 31B"),
        ]
    }

    /// Whether `model` is one of [`Self::cloud_choices`]'.
    pub fn preselected(model: &str) -> bool {
        Self::cloud_choices()
            .iter()
            .any(|choice| choice.model.model == model)
    }

    fn check(&self) -> Result<()> {
        if self.model.trim().is_empty() {
            bail!("pick a model to send to");
        }
        if let Some(effort) = &self.effort
            && !EFFORTS.contains(&effort.as_str())
        {
            bail!("unknown effort {effort:?}; known: {}", EFFORTS.join(", "));
        }
        Ok(())
    }
}
/// The labels the variant reads, sorted, as the run file lists them.
const USES_LABELS: [&str; 5] = ["addressee", "block_type", "cast", "refers_to", "speaker"];
/// The who's who labels, left out of a Send with the switch off.
const WHOS_WHO_LABELS: [&str; 3] = ["addressee", "refers_to", "speaker"];

/// `cfmt.prompts.SEND_3`: comparison 4's prompt with the series notes ahead of the lines and all
/// four tags after each line's ID, without `send@1`'s sentences on a chapter bible, which Send never
/// has (`send@2`), and with made-up characters in its example tags. Built
/// there from six older prompts; here it's the finished text.
const SYSTEM: &str = "\
You are an expert Japanese-to-English manga translator. Your translations are lettered into \
the original speech bubbles, so they must read naturally as English comics.\n\
\n\
You get Japanese text from a manga as numbered lines, in reading order and grouped by page. \
Each line is one block of lettered text: a speech bubble, a thought, a caption, a sound \
effect or a sign. A reading in 《》 right after a word is its furigana.\n\
\n\
After each line's ID, in parentheses, come its tags: what kind of text the line is and, \
where known, who says or thinks it, then after \"to:\" who it's said to, and after \"about:\" \
who it talks about, as in (dialogue, Taro; to: Hana; about: Jiro), (thought, Taro) or \
(sfx). A person confirmed these, so trust them over your own reading of the line. dialogue \
is said out loud; thought is the speaker thinking to themselves, not said to anyone; \
narration is a caption; background is text drawn into the scene; offpanel is said by someone \
outside the panel; sfx is a sound effect. \
\"unknown speaker\" and \"several speakers\" mean what they say. \"to:\" names who the line is \
said to, so who \"you\" is. \"about:\" names who the line talks about in the third person: where \
its he, she, him, her or unstated subject is neither the speaker nor the one spoken to, it \
means one of them, so match their gender. Never copy the tags or their parentheses into the \
English.\n\
\n\
Before the lines come the series notes: the series' characters, each with their English \
name, Japanese names (and how they're read, where given), gender and a note, and its terms, \
each with its Japanese, English and a note. The person translating the series wrote them, so \
they are confirmed. Follow them:\n\
- Use each character's English name and each term's English from the notes every time they \
come up, and follow their notes.\n\
- Use he, she and other pronouns that match the characters' genders in the notes. The tags \
say who a line is said to and about.\n\
- Furigana usually only shows how a word is read: translate the word as usual.\n\
\n\
Rules:\n\
- Translate every line into its own entry, keyed by its ID. Never merge lines, split a line, \
skip a line or move text from one line to another. When a sentence runs across several \
bubbles, split the English at the same points.\n\
- Keep translations concise, so they fit their bubbles.\n\
- Translate sound effects as English sound effects.\n\
- A line of only punctuation, such as …… or ！？, stays punctuation in English (\"...\" or \
\"!?\").\n\
- Reply with only a JSON object that maps every line ID to its English translation as a \
string, using exactly the IDs given. No notes, comments or Markdown.\n\
\n\
Example reply for lines 3-1 and 3-2:\n\
{\"3-1\": \"You actually came?!\", \"3-2\": \"Of course I did.\"}";

/// The prototype's variants the two switches pick, as runs are named: who's who on or off, then
/// the series' text off or on. [`PROMPTS`] holds each one's prompt in the same order.
pub const VARIANTS: [&str; 4] = [
    VARIANT,
    "send-about-style",
    "send-glossary",
    "send-glossary-about-style",
];

/// A run's kind: its variant before the model and the effort, as in `send` for
/// `send@google/gemma-4-31b-it+high`.
pub fn kind(variant: &str) -> &str {
    variant.split(['@', '+']).next().unwrap_or(variant)
}

/// Whether a run of `variant` covers the whole chapter, a Send's or stage 1's: the runs Write lists.
/// Others list only some lines, and are written from where they were asked (`crate::ask`).
pub fn whole_chapter(variant: &str) -> bool {
    let kind = kind(variant);
    kind == STAGE1 || VARIANTS.contains(&kind)
}

/// Where in [`VARIANTS`] and [`PROMPTS`] a Send with these switches is.
fn combination(whos_who: bool, series_text: bool) -> usize {
    usize::from(!whos_who) * 2 + usize::from(series_text)
}

/// `text` with its one `old` replaced: a prompt built from another fails loudly if that one
/// changes, as the prototype's `_replaced` does.
pub(crate) fn replaced(text: &str, old: &str, new: &str) -> String {
    assert_eq!(
        text.matches(old).count(),
        1,
        "expected {old:?} once in the prompt"
    );
    text.replacen(old, new, 1)
}

/// `cfmt.prompts._ABOUT_AND_STYLE`: the paragraph on the series' own text, ahead of the one on
/// the series notes.
fn with_series_text(system: &str) -> String {
    let notes = "Before the lines come the series notes:";
    replaced(
        system,
        notes,
        &format!(
            "First come <about_series>, what the series is about and notes on it, and <style_rules>, \
how its English should be written, both written by the person translating it. Use the first to \
understand the story and its setting, and follow its notes. Follow the style rules in every line, \
and where one disagrees with a rule below, follow the style rule.\n\n{notes}"
        ),
    )
}

/// `cfmt.prompts._WITHOUT_TAGS` and `_TAGS_IN_NOTES`: the sentences on the speaker, spoken-to and
/// talked-about tags, down to the block type.
fn without_whos_who(system: &str) -> String {
    let system = replaced(
        system,
        "After each line's ID, in parentheses, come its tags: what kind of text the line is and, \
where known, who says or thinks it, then after \"to:\" who it's said to, and after \"about:\" who it \
talks about, as in (dialogue, Taro; to: Hana; about: Jiro), (thought, Taro) or (sfx). A person \
confirmed these, so trust them over your own reading of the line.",
        "After each line's ID, in parentheses, comes what kind of text the line is, as in \
(dialogue), (thought) or (sfx). A person confirmed it, so trust it over your own reading of the \
line.",
    );
    let system = replaced(
        &system,
        " \"unknown speaker\" and \"several speakers\" mean what they say. \"to:\" names who the line \
is said to, so who \"you\" is. \"about:\" names who the line talks about in the third person: where \
its he, she, him, her or unstated subject is neither the speaker nor the one spoken to, it means one \
of them, so match their gender.",
        "",
    );
    let system = replaced(
        &system,
        "Never copy the tags or their parentheses into the English.",
        "Never copy the parentheses into the English.",
    );
    replaced(
        &system,
        " The tags say who a line is said to and about.",
        "",
    )
}

/// Each of [`VARIANTS`]' prompts: `cfmt.prompts.SEND_3`; `SEND_ABOUT_STYLE`, with a paragraph on
/// the series' own text; `SEND_GLOSSARY`, without the tag sentences; and
/// `SEND_GLOSSARY_ABOUT_STYLE`, `SEND_ABOUT_STYLE` without them.
pub static PROMPTS: LazyLock<[Prompt; 4]> = LazyLock::new(|| {
    let prompt = |id, version, system: String| Prompt {
        id,
        version,
        system: Box::leak(system.into_boxed_str()),
        repair: REPAIR,
    };
    let about_style = with_series_text(SYSTEM);
    [
        prompt("send", "3", SYSTEM.to_owned()),
        prompt("send-about-style", "2", about_style.clone()),
        prompt("send-glossary", "1", without_whos_who(SYSTEM)),
        prompt(
            "send-glossary-about-style",
            "1",
            without_whos_who(&about_style),
        ),
    ]
});

/// `cfmt.prompts.BASELINE.repair`, which every prompt shares.
const REPAIR: &str = "\
Your reply didn't give a usable translation for some lines ({problems}). Translate just \
these lines, each in its own entry, and reply with only a JSON object that maps each of \
these IDs to its English translation:\n\
\n\
{lines}";

/// The translation a block holds in Koharu.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct Held {
    pub text: String,
    /// The user typed it: Koharu records its origin as `User`.
    pub typed: bool,
    /// The run whose English it is, when one of ours wrote it (`send/<run id>`).
    pub run: Option<String>,
    /// An agent wrote it over MCP, as [`crate::agent::PRODUCER`].
    pub agent: bool,
}

impl Held {
    /// A Send run's English: written back from a run, not stage 1's kept one.
    pub fn sent(&self) -> bool {
        self.run
            .as_deref()
            .and_then(|run| split_ref(run).ok())
            .is_some_and(|(variant, _)| variant != STAGE1)
    }

    /// Who wrote a line, and when it's done (Design once): a line is done when a Send run or the user
    /// wrote it, or an agent, whose English is a deliberate edit as the user's is. Stage 1's draft
    /// isn't, nor is stage 1's kept run written back.
    pub fn done(&self) -> bool {
        self.typed || self.agent || self.sent()
    }
}

/// A line whose page needs OCR (`ChapterBlock::needs_ocr`): its text layer and its page, so the
/// window can name the page without the chapter's tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
pub struct NeedsOcr {
    pub layer: EntityId,
    /// The page's place in the project, from 1.
    pub page: u32,
}

/// A text block as Send reads it from Koharu.
#[derive(Clone, Debug)]
pub struct ChapterBlock {
    /// The text layer: what the editor selects.
    pub layer: EntityId,
    /// Its text content, where the source, the translation and the tags are. The block's ID in a run.
    pub content: EntityId,
    /// The page's place in the project, from 1.
    pub page: u32,
    pub source: String,
    pub held: Option<Held>,
    pub tags: Tags,
}

impl ChapterBlock {
    /// The prototype's `BlockLabel.scored`: whether the block is Send's to translate, by its tags.
    /// Still true for a line with no Japanese, which Send leaves out ([`Self::goes_out`]) but which
    /// the chapter's progress, the checks after Write and overflow count as a line to translate.
    pub fn sent(&self) -> bool {
        self.tags.translate && self.tags.block_type != BlockType::NotText
    }

    /// Whether Send or Ask sends it: it's Send's to translate and has Japanese to translate.
    pub fn goes_out(&self) -> bool {
        self.sent() && !self.no_japanese()
    }

    /// OCR read nothing for it, or never ran on its page. Send leaves it out and Write writes
    /// nothing to it: there's nothing to translate, and Koharu's scene refuses a translation on a
    /// block with no source text, which would fail the whole Write.
    pub fn no_japanese(&self) -> bool {
        self.source.trim().is_empty()
    }

    /// It has no Japanese and holds no done text (`Held::done`), so its page needs OCR. A box the
    /// user or an agent wrote English into has no Japanese on purpose; stage 1's draft doesn't
    /// count, being only a rough read.
    pub fn needs_ocr(&self) -> bool {
        self.no_japanese()
            && self
                .held
                .as_ref()
                .is_none_or(|held| !held.done() || held.text.trim().is_empty())
    }
}

/// Every text block of the chapter, in reading order.
pub fn blocks(snapshot: &Snapshot) -> Result<Vec<ChapterBlock>> {
    let mut out = Vec::new();
    for (index, page) in tags::chapter(snapshot)?.into_iter().enumerate() {
        for block in page.blocks {
            let held = snapshot
                .component::<Translation>(block.content)?
                .map(|translation| {
                    let run = match &translation.text.origin {
                        Origin::Generated(generation)
                            if generation.producer.as_str() == crate::writeback::PRODUCER =>
                        {
                            generation
                                .model
                                .clone()
                                .filter(|model| split_ref(model).is_ok())
                        }
                        _ => None,
                    };
                    Held {
                        typed: matches!(translation.text.origin, Origin::User),
                        agent: matches!(&translation.text.origin, Origin::Generated(generation)
                            if generation.producer.as_str() == crate::agent::PRODUCER),
                        text: translation.text.value,
                        run,
                    }
                });
            out.push(ChapterBlock {
                layer: block.layer,
                content: block.content,
                page: index as u32 + 1,
                source: block.source,
                held,
                tags: block.tags,
            });
        }
    }
    Ok(out)
}

/// Each character's and term's lines in the chapter, by the series home's "Comes up in" match.
pub fn appearances(series: &Series, blocks: &[ChapterBlock]) -> BTreeMap<String, u32> {
    let lines = blocks
        .iter()
        .map(|block| series::Line {
            source: &block.source,
            tagged: block.tags.characters(),
        })
        .collect::<Vec<_>>();
    series::appearances(series, &lines)
}

/// The characters and terms a Send sends unless the Chapter tab changes it: those that come
/// up in the chapter, and those pinned to go with every chapter.
pub fn needed(series: &Series, blocks: &[ChapterBlock]) -> BTreeSet<String> {
    let lines = appearances(series, blocks);
    let comes_up = |id: &String| lines.get(id).is_some_and(|&count| count > 0);
    let characters = series
        .characters
        .iter()
        .filter(|character| character.always_send || comes_up(&character.id))
        .map(|character| character.id.clone());
    let terms = series
        .terms
        .iter()
        .filter(|term| term.always_send || comes_up(&term.id))
        .map(|term| term.id.clone());
    characters.chain(terms).collect()
}

/// Python's truthiness for an optional string: None and "" are both missing.
fn chosen(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

/// Character ID to the English name the user chose, else its first Japanese name.
pub fn english_names(series: &Series) -> BTreeMap<String, String> {
    series
        .characters
        .iter()
        .map(|character| {
            // Divergence: the prototype fails on a character with no Japanese name; its ID stands in.
            let first = character.names_ja.first().unwrap_or(&character.id);
            let name = chosen(&character.english).unwrap_or(first);
            (character.id.clone(), name.to_owned())
        })
        .collect()
}

/// `series.json` as Send sees it: each character's chosen English, Japanese names, reading, gender
/// and note, and each term's Japanese, chosen English and note.
pub fn series_notes(series: &Series) -> String {
    let mut out = Vec::new();
    if !series.characters.is_empty() {
        out.push("Characters:".to_owned());
        for character in &series.characters {
            let first = character.names_ja.first().unwrap_or(&character.id);
            let name = match chosen(&character.english) {
                Some(english) => english.to_owned(),
                None => format!("{first} (no English name chosen yet)"),
            };
            let reading = chosen(&character.reading).map(|reading| format!("; read {reading}"));
            let names = character.names_ja.join(", ") + &reading.unwrap_or_default();
            let gender = match character.gender {
                crate::series::Gender::Male => "male",
                crate::series::Gender::Female => "female",
                crate::series::Gender::Nonbinary => "nonbinary",
                crate::series::Gender::Unknown => "gender unknown",
            };
            let details = std::iter::once(gender)
                .chain(chosen(&character.note))
                .collect::<Vec<_>>()
                .join("; ");
            out.push(format!("- {name} ({names}): {details}"));
        }
    }
    if !series.terms.is_empty() {
        out.push("Terms:".to_owned());
        for term in &series.terms {
            let english = chosen(&term.english).unwrap_or("(no English chosen yet)");
            let note = chosen(&term.note)
                .map(|note| format!(" ({note})"))
                .unwrap_or_default();
            out.push(format!("- {}: {english}{note}", term.source_ja.join(", ")));
        }
    }
    if out.is_empty() {
        "(No series notes.)".to_owned()
    } else {
        out.join("\n")
    }
}

/// The prototype's `series_text` for `send-about-style`: the series' summary and translation notes
/// in `<about_series>`, then its style rules in `<style_rules>`, each `(None.)` when empty, and a
/// blank line after. Never the personal notes (`synopsis`).
pub fn series_text(series: &Series) -> String {
    let about = [&series.summary, &series.notes]
        .into_iter()
        .filter_map(|text| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let style = series.style.as_deref().map_or("", str::trim);
    let or_none = |text: &str| {
        if text.is_empty() {
            "(None.)".to_owned()
        } else {
            text.to_owned()
        }
    };
    format!(
        "<about_series>\n{}\n</about_series>\n\n<style_rules>\n{}\n</style_rules>\n\n",
        or_none(&about),
        or_none(style)
    )
}

/// `thought, Taro Yamada`, `dialogue, unknown speaker`, or just `sfx` for a line with no speaker.
fn speaker_tag(tags: &Tags, names: &BTreeMap<String, String>) -> String {
    let kind = tags.block_type.name();
    let Some(speaker) = tags
        .speaker
        .as_deref()
        .filter(|speaker| !speaker.is_empty())
    else {
        return kind.to_owned();
    };
    let who = match speaker {
        "unknown" => "unknown speaker",
        "multiple" => "several speakers",
        id => names.get(id).map_or("unknown speaker", String::as_str),
    };
    format!("{kind}, {who}")
}

/// The speaker tag, then who the line is said to and who it talks about, where tagged:
/// `dialogue, Taro; to: Hana; about: Jiro`.
pub fn send_tag(tags: &Tags, names: &BTreeMap<String, String>) -> String {
    let mut parts = vec![speaker_tag(tags, names)];
    for (label, who) in [("to", &tags.addressee), ("about", &tags.refers_to)] {
        if !who.is_empty() {
            let named = who
                .iter()
                .map(|id| names.get(id).unwrap_or(id).as_str())
                .collect::<Vec<_>>();
            parts.push(format!("{label}: {}", named.join(", ")));
        }
    }
    parts.join("; ")
}

/// The chapter as Send sends it.
#[derive(Clone, Debug)]
pub struct Chapter {
    pub series: String,
    pub chapter: String,
    /// The blocks Send translates, in reading order.
    pub sent: Vec<ChapterBlock>,
    pub lines: Vec<Line>,
    pub pages: Vec<u32>,
    /// The IDs of the characters and terms in its notes, in the series' order.
    pub glossary: Vec<String>,
    /// Whether the lines' tags carry who's who: the switch's state when it was made.
    pub whos_who: bool,
    /// The series' summary and notes, and its style rules, in their tags: how the user message
    /// opens, ahead of the series notes. Empty with the series' switch off.
    pub about: String,
    /// Its series notes (the glossary) as the user message has them.
    pub notes: String,
    pub user: String,
    /// The prompt it goes out on: one of [`PROMPTS`].
    pub prompt: &'static Prompt,
    /// Its run's variant before the model: one of [`VARIANTS`].
    pub kind: &'static str,
}

impl Chapter {
    /// The chapter with only the characters and terms in `glossary` in its notes. The tags still
    /// name every character by their English, picked or not. Without `whos_who`, a tag is the
    /// line's type alone.
    pub fn new(
        series: &Series,
        glossary: &BTreeSet<String>,
        chapter: &str,
        blocks: &[ChapterBlock],
        whos_who: bool,
    ) -> Self {
        let names = english_names(series);
        let notes = series.only(glossary);
        let sent = blocks
            .iter()
            .filter(|block| block.goes_out())
            .cloned()
            .collect::<Vec<_>>();
        // The prototype's `number_lines`: blocks left out leave gaps in the page order, but the
        // numbering doesn't, so the model never wonders where 3-3 went.
        let mut counts = BTreeMap::<u32, u32>::new();
        let lines = sent
            .iter()
            .map(|block| {
                let n = counts.entry(block.page).or_default();
                *n += 1;
                Line {
                    id: format!("{}-{n}", block.page),
                    block_id: block.content.to_string(),
                    page: block.page,
                    text: block.source.clone(),
                    tag: Some(if whos_who {
                        send_tag(&block.tags, &names)
                    } else {
                        block.tags.block_type.name().to_owned()
                    }),
                }
            })
            .collect::<Vec<_>>();
        let mut pages = lines.iter().map(|line| line.page).collect::<Vec<_>>();
        pages.dedup();
        let notes_text = series_notes(&notes);
        let about = if series.send_series_text {
            series_text(series)
        } else {
            String::new()
        };
        let user = format!(
            "{about}The series notes:\n\n{notes_text}\n\nA whole manga chapter, {} pages with text:\n\n{}",
            pages.len(),
            render_lines(&lines)
        );
        Self {
            series: series.series.clone(),
            chapter: chapter.to_owned(),
            sent,
            lines,
            pages,
            glossary: notes.ids().cloned().collect(),
            whos_who,
            about,
            notes: notes_text,
            user,
            prompt: &PROMPTS[combination(whos_who, series.send_series_text)],
            kind: VARIANTS[combination(whos_who, series.send_series_text)],
        }
    }

    /// The labels its lines carry, as the run file lists them.
    fn uses_labels(&self) -> Vec<String> {
        USES_LABELS
            .into_iter()
            .filter(|label| self.whos_who || !WHOS_WHO_LABELS.contains(label))
            .map(str::to_owned)
            .collect()
    }

    /// What one Send on `model` should cost before retries: one call, with room for reasoning, and
    /// the input count corrected by the series' past runs on the model. The output's count was
    /// within 3% on Sonnet, so it stays as it is.
    pub fn estimate(&self, info: &ModelInfo, model: &SendModel, runs: &Runs) -> Result<Estimate> {
        let correction = runs.input_correction(&model.id())?;
        let counted = estimate_message_tokens(&self.prompt.opening(&self.user));
        let input_tokens = correction
            .as_ref()
            .map_or(counted, |correction| correction.apply(counted));
        let output_tokens =
            info.with_reasoning(expected_output_tokens(&self.lines), model.effort.as_deref());
        Ok(Estimate {
            calls: 1,
            input_tokens,
            output_tokens,
            cost_usd: info.cost(input_tokens, output_tokens),
            models: [info.model.clone()].into(),
            correction,
            unpriced: info.unpriced.clone(),
        })
    }
}

/// What a Send did.
#[derive(Clone, Debug, Serialize, Type)]
pub struct Sent {
    /// `<variant>/<run id>`, as in `send/20261022-080855`.
    pub run: String,
    /// None when the cap or a Stop ended it part way: the calls that ended are in the run log.
    pub translation: Option<ChapterTranslation>,
    /// How it ended part way, said after the run's name.
    pub stopped: Option<String>,
    /// Why the last call got no reply, when that left lines without English.
    pub error: Option<String>,
}

/// What a running Send shares with the window: its Stop, and how many of its
/// calls have ended, so a slow Send can be told from a hung one.
#[derive(Debug, Default)]
pub struct Control {
    stop: CancellationToken,
    calls: AtomicUsize,
}

impl Control {
    /// Ends the run at once, dropping the call in flight. The calls that ended stay in the run log,
    /// and the run has no translation, as when the cap stops it.
    pub fn stop(&self) {
        self.stop.cancel();
    }

    /// The calls that have ended so far.
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }

    /// Counts a call that ended, for [`Control::calls`].
    pub(crate) fn count_call(&self) {
        self.calls.fetch_add(1, Ordering::Relaxed);
    }

    /// Ends when [`Control::stop`] is called.
    pub(crate) async fn stopped(&self) {
        self.stop.cancelled().await;
    }
}

/// Sends the chapter to `model`, through `client`, with `info` its prices. On OpenRouter and on a
/// hosted API's key it costs money: refused before any call if the estimate is over `cap_usd`, and
/// stopped by the client's budget during the run. `control` can stop it at any time. Every call is in the run log the
/// moment it ends.
pub async fn send(
    client: &mut impl Chat,
    info: &ModelInfo,
    model: &SendModel,
    cap_usd: f64,
    runs: &Runs,
    chapter: &Chapter,
    control: &Control,
) -> Result<Sent> {
    model.check()?;
    if chapter.lines.is_empty() {
        bail!(
            "no block of the chapter is sent: every one is not_text, has Translate off or has no Japanese"
        );
    }
    let variant = model.variant(chapter.kind);
    let estimate = chapter.estimate(info, model, runs)?;
    if estimate.cost_usd > cap_usd {
        return Err(BudgetExceeded(format!(
            "the estimate (${:.4}) is over the ${cap_usd:.2} cap for one run",
            estimate.cost_usd
        ))
        .into());
    }
    let run_id = runs.new_run(&variant)?;
    let run = format!("{variant}/{run_id}");
    let (series, name) = (chapter.series.as_str(), chapter.chapter.as_str());
    let mut run_log = RunLog::new(|log| {
        runs.save_call_log(&variant, &run_id, series, name, log)?;
        control.count_call();
        Ok(())
    });
    let started = Instant::now();
    let id = model.id();
    // None when stopped: the call in flight is dropped with the request it was waiting on.
    let translated = tokio::select! {
        out = translate_lines(
            client,
            (&id, model.effort.as_deref()),
            chapter.prompt,
            &chapter.lines,
            &chapter.user,
            (series, name, &chapter.pages),
            &mut run_log,
        ) => Some(out),
        () = control.stopped() => None,
    };
    let out = match translated {
        None => {
            let stopped = match run_log.records.len() {
                0 => {
                    runs.discard_if_empty(&variant, &run_id);
                    "was stopped before any call ended".to_owned()
                }
                1 => "was stopped after 1 call, which is in the run log".to_owned(),
                calls => format!("was stopped after {calls} calls, which are in the run log"),
            };
            return Ok(Sent {
                run,
                translation: None,
                stopped: Some(stopped),
                error: None,
            });
        }
        Some(Ok(out)) => out,
        Some(Err(error)) if error.is::<BudgetExceeded>() => {
            return Ok(Sent {
                run,
                translation: None,
                stopped: Some(format!(
                    "stopped part way: {error}. Its calls are in the run log"
                )),
                error: None,
            });
        }
        Some(Err(error)) => {
            runs.discard_if_empty(&variant, &run_id);
            return Err(error);
        }
    };
    let error = run_log.error.take();
    if let Some(error) = error.as_ref().filter(|_| out.is_empty()) {
        bail!("{error}. The calls are in {run}'s run log");
    }
    let translation = ChapterTranslation {
        variant: variant.clone(),
        series: series.to_owned(),
        chapter: name.to_owned(),
        created_at: crate::runs::now(),
        blocks: chapter
            .sent
            .iter()
            .map(|block| {
                let id = block.content.to_string();
                let english = out.get(&id).cloned();
                BlockTranslation::new(id, Some(block.source.clone()), english)
            })
            .collect(),
        calls: run_log.records,
        wall_seconds: Some((started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0),
        uses_labels: chapter.uses_labels(),
        glossary: Some(chapter.glossary.clone()),
    };
    runs.save(&run_id, &translation)?;
    Ok(Sent {
        run,
        translation: Some(translation),
        stopped: None,
        error,
    })
}

/// Keeps stage 1's text as a `stage1` run, the prototype's `stage1` variant, before the first Send
/// replaces it: what Koharu holds for each block Send translates. Returns the run, or None when the
/// chapter has one already, when one of our runs' English was written into it since, or when it
/// holds no text to keep.
pub fn keep_stage1(runs: &Runs, chapter: &Chapter, all: &[ChapterBlock]) -> Result<Option<String>> {
    let started = Instant::now();
    let kept = !runs
        .of_chapter(STAGE1, &chapter.series, &chapter.chapter)?
        .is_empty();
    let replaced = all
        .iter()
        .any(|block| block.held.as_ref().is_some_and(|held| held.run.is_some()));
    let held = |block: &ChapterBlock| {
        block
            .held
            .as_ref()
            .map(|held| held.text.clone())
            .filter(|text| !text.is_empty())
    };
    if kept || replaced || !chapter.sent.iter().any(|block| held(block).is_some()) {
        return Ok(None);
    }
    let run_id = runs.new_run(STAGE1)?;
    let translation = ChapterTranslation {
        variant: STAGE1.to_owned(),
        series: chapter.series.clone(),
        chapter: chapter.chapter.clone(),
        created_at: crate::runs::now(),
        blocks: chapter
            .sent
            .iter()
            // No source: the Japanese stage 1 translated may have been edited since, and the
            // draft holds no record of it.
            .map(|block| BlockTranslation::new(block.content.to_string(), None, held(block)))
            .collect(),
        calls: Vec::new(),
        wall_seconds: Some((started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0),
        uses_labels: Vec::new(),
        glossary: None,
    };
    runs.save(&run_id, &translation)?;
    Ok(Some(format!("{STAGE1}/{run_id}")))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::{
        contract::{ChatRequest, ChatResult},
        runs::CallLog,
        series::Character,
    };

    #[test]
    fn the_picker_shows_the_preselected_and_found_models_until_hidden_and_others_once_added() {
        let model = |source, model: &str| SendModel {
            source,
            model: model.to_owned(),
            effort: None,
        };
        let own = model(Source::OpenRouter, MODEL);
        let other = model(Source::OpenRouter, "qwen/qwen3.8-27b");
        let local = model(Source::LmStudio, "qwen3.8-27b");
        let mut shown = ShownModels::default();
        assert!(shown.shows(&own) && shown.shows(&local) && !shown.shows(&other));

        shown.set(&own, false);
        shown.set(&local, false);
        shown.set(&other, true);
        assert!(!shown.shows(&own) && !shown.shows(&local) && shown.shows(&other));
        // The same model on LM Studio is its own choice.
        assert!(shown.shows(&model(Source::Ollama, "qwen3.8-27b")));

        shown.set(&own, true);
        shown.set(&other, false);
        assert!(shown.shows(&own) && !shown.shows(&other));
        assert_eq!(shown.added, BTreeSet::new());
        assert_eq!(
            shown.hidden,
            BTreeSet::from(["lmstudio/qwen3.8-27b".to_owned()])
        );
    }

    #[test]
    fn hiding_the_default_clears_it_and_a_file_without_one_loads() {
        let local = SendModel {
            source: Source::LmStudio,
            model: "qwen3.8-27b".to_owned(),
            effort: Some("low".to_owned()),
        };
        let mut shown: ShownModels =
            serde_json::from_str(r#"{"added":[],"hidden":["lmstudio/qwen3.8-27b"]}"#).unwrap();
        assert_eq!(shown.default, None);

        shown.default = Some(local.clone());
        // Hidden, it isn't a default the picker can start on.
        assert_eq!(shown.default_model(), None);
        shown.set(&local, true);
        assert_eq!(shown.default_model(), Some(&local));

        // Hidden from any effort, it goes.
        let any_effort = SendModel {
            effort: None,
            ..local.clone()
        };
        shown.set(&any_effort, false);
        assert_eq!(shown.default, None);
    }

    /// A model that gives back its replies in turn; an `Err` stands for what retrying can't fix.
    pub(crate) struct Replies(pub(crate) VecDeque<Result<String>>, pub(crate) usize);

    impl Chat for Replies {
        async fn chat(&mut self, request: ChatRequest<'_>) -> Result<ChatResult> {
            self.1 += 1;
            let text = self.0.pop_front().expect("a reply for every call")?;
            let mut log = CallLog::new(&request, serde_json::json!({}));
            log.output = Some(text.clone());
            log.cost_usd = Some(0.01);
            Ok(ChatResult {
                text: Some(text),
                log,
            })
        }
    }

    /// Gives its replies, then fails each call as a provider that keeps answering 503 does.
    pub(crate) struct Down(pub(crate) Replies);

    pub(crate) const BUSY: &str =
        "Gemini 503: This model is experiencing high demand (after 4 tries)";

    impl Chat for Down {
        async fn chat(&mut self, request: ChatRequest<'_>) -> Result<ChatResult> {
            if !self.0.0.is_empty() {
                return self.0.chat(request).await;
            }
            let mut log = CallLog::new(&request, serde_json::json!({}));
            log.error = Some(BUSY.to_owned());
            Ok(ChatResult { text: None, log })
        }
    }

    pub(crate) fn info() -> ModelInfo {
        ModelInfo {
            model: MODEL.to_owned(),
            input_per_token: 3e-6,
            output_per_token: 15e-6,
            max_output_tokens: None,
            parameters: None,
            open_weights: false,
            turns_off: false,
            input_modalities: None,
            unpriced: None,
        }
    }

    pub(crate) fn series() -> Series {
        let mut series = Series::new("test", None);
        series.characters.push(Character {
            id: "tomo".into(),
            names_ja: vec!["トモ".into()],
            reading: None,
            gender: crate::series::Gender::Male,
            english: Some("Tomo".into()),
            note: None,
            always_send: false,
        });
        series
    }

    /// The chapter with the whole series' glossary.
    pub(crate) fn chapter(series: &Series, blocks: &[ChapterBlock]) -> Chapter {
        Chapter::new(
            series,
            &series.ids().cloned().collect(),
            "ch01",
            blocks,
            true,
        )
    }

    pub(crate) fn block(page: u32, source: &str, held: Option<&str>) -> ChapterBlock {
        ChapterBlock {
            layer: EntityId::new(),
            content: EntityId::new(),
            page,
            source: source.to_owned(),
            held: held.map(|text| Held {
                text: text.to_owned(),
                typed: false,
                run: None,
                agent: false,
            }),
            tags: Tags::guess(Some("dev.koharu.text.dialogue")),
        }
    }

    fn reply(chapter: &Chapter, skip: &[&str]) -> String {
        let pairs = chapter
            .lines
            .iter()
            .filter(|line| !skip.contains(&line.id.as_str()))
            .map(|line| (line.id.clone(), format!("EN {}", line.id)))
            .collect::<BTreeMap<_, _>>();
        serde_json::to_string(&pairs).unwrap()
    }

    #[test]
    fn the_switches_pick_one_of_four_variants_each_named_after_its_prompt() {
        let mut series = series();
        let mut speaking = block(1, "トモ！", None);
        speaking.tags.speaker = Some("tomo".into());
        let blocks = [speaking];
        let mut picked = Vec::new();
        for series_text in [false, true] {
            series.send_series_text = series_text;
            for whos_who in [true, false] {
                let chapter = Chapter::new(
                    &series,
                    &series.ids().cloned().collect(),
                    "ch01",
                    &blocks,
                    whos_who,
                );
                assert_eq!(
                    chapter.kind, chapter.prompt.id,
                    "runs are named after the prompt"
                );
                // A prompt describes the who's who tags only when the lines carry them.
                assert_eq!(chapter.prompt.system.contains("\"to:\""), whos_who);
                assert_eq!(
                    chapter.lines[0].tag.as_ref().unwrap().contains(','),
                    whos_who
                );
                assert_eq!(
                    chapter.prompt.system.contains("<about_series>"),
                    series_text
                );
                // No prompt names a real series' characters.
                assert!(!chapter.prompt.system.contains("Wim"));
                picked.push((chapter.prompt.id, chapter.prompt.version));
            }
        }
        assert_eq!(
            picked,
            [
                ("send", "3"),
                ("send-glossary", "1"),
                ("send-about-style", "2"),
                ("send-glossary-about-style", "1"),
            ]
        );
    }

    #[test]
    fn the_series_switch_picks_send_about_style() {
        let blocks = [block(1, "トモ！", None)];
        let mut series = series();
        series.summary = Some("A shop.".into());
        series.synopsis = Some("Later on.".into());
        let off = chapter(&series, &blocks);
        assert_eq!(
            (off.kind, off.prompt.id, off.prompt.version),
            (VARIANT, "send", "3")
        );
        assert!(off.user.starts_with("The series notes:"));

        series.send_series_text = true;
        let on = chapter(&series, &blocks);
        assert_eq!(
            (on.kind, on.prompt.id),
            ("send-about-style", "send-about-style")
        );
        assert!(on.user.starts_with(
            "<about_series>\nA shop.\n</about_series>\n\n<style_rules>\n(None.)\n</style_rules>\n\nThe series notes:"
        ));
        assert!(!on.user.contains("Later on."), "never the synopsis");
        assert_eq!(
            on.user.strip_suffix(off.user.as_str()).map(str::len),
            Some(on.about.len())
        );
        assert_eq!(
            SendModel::default().variant(on.kind),
            "send-about-style",
            "named after the prototype's variant"
        );
    }

    #[tokio::test]
    async fn a_send_saves_its_run_and_every_call() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let blocks = [
            block(1, "トモ！", None),
            block(1, "はい", None),
            block(3, "……", None),
        ];
        let chapter = chapter(&series(), &blocks);
        let mut model = Replies(
            [Ok(reply(&chapter, &["1-2"])), Ok(reply(&chapter, &[]))].into(),
            0,
        );
        let sent = send(
            &mut model,
            &info(),
            &SendModel::default(),
            1.0,
            &runs,
            &chapter,
            &Control::default(),
        )
        .await
        .unwrap();

        let (variant, run_id) = split_ref(&sent.run).unwrap();
        assert_eq!(variant, VARIANT);
        let saved = runs.load(VARIANT, run_id, "test", "ch01").unwrap();
        assert_eq!(Some(&saved), sent.translation.as_ref());
        let english = saved
            .blocks
            .iter()
            .map(|b| b.translation.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(english, [Some("EN 1-1"), Some("EN 1-2"), Some("EN 3-1")]);
        assert_eq!(saved.blocks[0].id, blocks[0].content.to_string());
        let sources = saved
            .blocks
            .iter()
            .map(|b| b.source.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(sources, [Some("トモ！"), Some("はい"), Some("……")]);
        assert_eq!(saved.uses_labels, USES_LABELS);
        assert_eq!(saved.glossary.as_deref(), Some(&["tomo".to_owned()][..]));
        assert_eq!(saved.calls.len(), 2);
        assert_eq!(saved.calls[1].attempt, 2);
        assert_eq!(saved.cost_usd(), Some(0.02));
        let calls = runs.calls_dir(VARIANT, run_id, "test", "ch01");
        for call in ["0001-translate.json", "0002-translate.json"] {
            let log: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(calls.join(call)).unwrap()).unwrap();
            assert_eq!(log["prompt_version"], PROMPTS[0].version);
            assert_eq!(log["inputs"]["pages"], serde_json::json!([1, 3]));
        }
        assert_eq!(runs.of_chapter(VARIANT, "test", "ch01").unwrap(), [run_id]);
    }

    #[tokio::test]
    async fn an_estimate_over_the_cap_is_refused_before_any_call() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let chapter = chapter(&series(), &[block(1, "トモ！", None)]);
        let mut model = Replies(VecDeque::new(), 0);
        let error = send(
            &mut model,
            &info(),
            &SendModel::default(),
            0.0001,
            &runs,
            &chapter,
            &Control::default(),
        )
        .await
        .unwrap_err();
        assert!(error.is::<BudgetExceeded>());
        assert_eq!(model.1, 0);
        assert!(runs.list(VARIANT).unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_cap_stops_a_run_part_way_and_keeps_its_log() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let chapter = chapter(
            &series(),
            &[block(1, "トモ！", None), block(1, "はい", None)],
        );
        let stop = Err(BudgetExceeded("the next call would cross the cap".into()).into());
        let mut model = Replies([Ok(reply(&chapter, &["1-2"])), stop].into(), 0);
        let sent = send(
            &mut model,
            &info(),
            &SendModel::default(),
            1.0,
            &runs,
            &chapter,
            &Control::default(),
        )
        .await
        .unwrap();
        assert!(sent.translation.is_none());
        assert!(sent.stopped.unwrap().contains("cross the cap"));
        let (_, run_id) = split_ref(&sent.run).unwrap();
        assert!(
            runs.calls_dir(VARIANT, run_id, "test", "ch01")
                .join("0001-translate.json")
                .is_file()
        );
        assert!(runs.of_chapter(VARIANT, "test", "ch01").unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_provider_that_is_down_fails_the_send_with_its_reason() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let chapter = chapter(
            &series(),
            &[block(1, "トモ！", None), block(1, "はい", None)],
        );
        let run = async |replies: Vec<Result<String>>| {
            send(
                &mut Down(Replies(replies.into(), 0)),
                &info(),
                &SendModel::default(),
                1.0,
                &runs,
                &chapter,
                &Control::default(),
            )
            .await
        };
        let error = run(Vec::new()).await.unwrap_err().to_string();
        assert!(error.starts_with(BUSY), "{error}");
        assert!(error.ends_with("'s run log"), "{error}");
        assert!(runs.of_chapter(VARIANT, "test", "ch01").unwrap().is_empty());

        let some = run(vec![Ok(reply(&chapter, &["1-2"]))]).await.unwrap();
        assert_eq!(some.error.as_deref(), Some(BUSY));
        assert_eq!(some.translation.unwrap().translated(), 1);
    }

    /// Replies, but stops the run at the given call and then never answers it.
    struct StopsAt<'a>(Replies, usize, &'a Control);

    impl Chat for StopsAt<'_> {
        async fn chat(&mut self, request: ChatRequest<'_>) -> Result<ChatResult> {
            if self.0.1 + 1 == self.1 {
                self.2.stop();
                std::future::pending::<()>().await;
            }
            self.0.chat(request).await
        }
    }

    #[tokio::test]
    async fn a_stop_ends_the_run_and_keeps_the_calls_that_ended() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let chapter = chapter(
            &series(),
            &[block(1, "トモ！", None), block(1, "はい", None)],
        );
        let control = Control::default();
        // The first reply leaves a line out, so a second call asks for it, and the stop comes then.
        let replies = Replies([Ok(reply(&chapter, &["1-2"]))].into(), 0);
        let mut model = StopsAt(replies, 2, &control);
        let sent = send(
            &mut model,
            &info(),
            &SendModel::default(),
            1.0,
            &runs,
            &chapter,
            &control,
        )
        .await
        .unwrap();
        assert!(sent.translation.is_none());
        assert_eq!(
            sent.stopped.as_deref(),
            Some("was stopped after 1 call, which is in the run log")
        );
        assert_eq!(control.calls(), 1);
        let (_, run_id) = split_ref(&sent.run).unwrap();
        assert!(
            runs.calls_dir(VARIANT, run_id, "test", "ch01")
                .join("0001-translate.json")
                .is_file()
        );
    }

    #[tokio::test]
    async fn a_stop_before_any_call_ended_leaves_no_run() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let chapter = chapter(&series(), &[block(1, "トモ！", None)]);
        let control = Control::default();
        let mut model = StopsAt(Replies(VecDeque::new(), 0), 1, &control);
        let sent = send(
            &mut model,
            &info(),
            &SendModel::default(),
            1.0,
            &runs,
            &chapter,
            &control,
        )
        .await
        .unwrap();
        assert_eq!(
            sent.stopped.as_deref(),
            Some("was stopped before any call ended")
        );
        assert!(runs.list(VARIANT).unwrap().is_empty());
    }

    #[test]
    fn stage_1_is_kept_once_and_only_before_a_run_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let mut blocks = vec![
            block(1, "トモ！", Some("Tomo!")),
            block(1, "はい", Some("")),
        ];
        let mut off = block(1, "OK", Some("OK"));
        off.tags.translate = false;
        blocks.push(off);
        let chapter = chapter(&series(), &blocks);

        let kept = keep_stage1(&runs, &chapter, &blocks).unwrap().unwrap();
        let (_, run_id) = split_ref(&kept).unwrap();
        let saved = runs.load(STAGE1, run_id, "test", "ch01").unwrap();
        let held = saved
            .blocks
            .iter()
            .map(|b| b.translation.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(held, [Some("Tomo!"), None]);
        assert!(saved.blocks.iter().all(|b| b.source.is_none()));
        assert!(saved.calls.is_empty() && saved.uses_labels.is_empty());
        assert_eq!(keep_stage1(&runs, &chapter, &blocks).unwrap(), None);

        let other = Runs::new(&folder.path().join("other"));
        blocks[0].held.as_mut().unwrap().run = Some("send/20261022-101500".into());
        assert_eq!(keep_stage1(&other, &chapter, &blocks).unwrap(), None);
    }

    #[test]
    fn only_what_comes_up_and_the_pinned_go_out() {
        let mut series = series();
        let entry = |id: &str, ja: &str, english: &str| crate::series::Term {
            id: id.into(),
            source_ja: vec![ja.into()],
            english: Some(english.into()),
            note: None,
            always_send: false,
            category: None,
        };
        series.terms.push(entry("heal", "ヒール", "heal"));
        series.terms.push(entry("guild", "ギルド", "guild"));
        let mut pinned = entry("rule", "掟", "the Rule");
        pinned.always_send = true;
        series.terms.push(pinned);
        let mut tagged = block(1, "……", None);
        tagged.tags.speaker = Some("tomo".into());
        let blocks = [tagged, block(1, "ヒールをかける", None)];

        let needed = needed(&series, &blocks);
        assert_eq!(
            needed.iter().map(String::as_str).collect::<Vec<_>>(),
            ["heal", "rule", "tomo"],
            "tomo by his tag, heal by its form, rule by its pin; never guild"
        );
        let chapter = Chapter::new(&series, &needed, "ch01", &blocks, true);
        assert_eq!(
            chapter.glossary,
            ["tomo", "heal", "rule"],
            "the series' order"
        );
        assert!(chapter.user.contains("- ヒール: heal") && chapter.user.contains("the Rule"));
        assert!(!chapter.user.contains("guild"));
        assert_eq!(chapter.lines[0].tag.as_deref(), Some("dialogue, Tomo"));

        let none = Chapter::new(&series, &BTreeSet::new(), "ch01", &blocks, true);
        assert!(none.user.contains("(No series notes.)"));
        assert_eq!(
            none.lines[0].tag.as_deref(),
            Some("dialogue, Tomo"),
            "a tag names a character left out"
        );

        // The who's who switch off: the type alone, and the run lists only what it sent.
        let hidden = Chapter::new(&series, &needed, "ch01", &blocks, false);
        assert_eq!(hidden.lines[0].tag.as_deref(), Some("dialogue"));
        assert_eq!(hidden.uses_labels(), ["block_type", "cast"]);
        assert_eq!(chapter.uses_labels(), USES_LABELS);
    }

    #[test]
    fn untranslated_and_not_text_blocks_are_not_sent() {
        let mut off = block(2, "OK", None);
        off.tags.translate = false;
        let mut art = block(2, "♡", None);
        art.tags.block_type = BlockType::NotText;
        let chapter = chapter(&series(), &[off, art, block(2, "トモ", None)]);
        assert_eq!(chapter.lines.len(), 1);
        assert_eq!(chapter.lines[0].id, "2-1");
        assert!(chapter.user.contains("1 pages with text"));
    }

    #[test]
    fn a_run_is_named_for_its_model_as_the_prototype_names_it() {
        let model = |source, model: &str, effort: Option<&str>| SendModel {
            source,
            model: model.to_owned(),
            effort: effort.map(str::to_owned),
        };
        let cases = [
            (SendModel::default(), MODEL, "send"),
            (
                model(Source::OpenRouter, MODEL, Some("xhigh")),
                MODEL,
                "send+xhigh",
            ),
            (
                model(
                    Source::OpenRouter,
                    "anthropic/claude-haiku-5.5",
                    Some("xhigh"),
                ),
                "anthropic/claude-haiku-5.5",
                "send@anthropic/claude-haiku-5.5+xhigh",
            ),
            (
                model(Source::LmStudio, "google/gemma-4-31b", None),
                "lmstudio/google/gemma-4-31b",
                "send@lmstudio/google/gemma-4-31b",
            ),
            (
                model(Source::Ollama, "gemma4:31b", None),
                "ollama/gemma4:31b",
                "send@ollama/gemma4:31b",
            ),
        ];
        for (model, id, variant) in cases {
            assert_eq!(
                (model.id().as_str(), model.variant(VARIANT).as_str()),
                (id, variant)
            );
        }
        assert!(
            model(Source::OpenRouter, MODEL, Some("huge"))
                .check()
                .is_err()
        );
        assert!(model(Source::LmStudio, " ", None).check().is_err());
    }

    #[tokio::test]
    async fn a_run_on_another_model_goes_in_its_own_folder() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let chapter = chapter(&series(), &[block(1, "トモ！", None)]);
        let mut client = Replies([Ok(reply(&chapter, &[]))].into(), 0);
        let local = SendModel {
            source: Source::LmStudio,
            model: "google/gemma-4-31b".into(),
            effort: None,
        };
        let sent = send(
            &mut client,
            &info(),
            &local,
            1.0,
            &runs,
            &chapter,
            &Control::default(),
        )
        .await
        .unwrap();
        assert!(sent.run.starts_with("send@lmstudio/google/gemma-4-31b/"));
        let (variant, run_id) = split_ref(&sent.run).unwrap();
        let saved = runs.load(variant, run_id, "test", "ch01").unwrap();
        assert_eq!(saved.variant, variant);
        assert_eq!(
            saved.calls[0].model.as_deref(),
            Some("lmstudio/google/gemma-4-31b")
        );
        assert!(runs.list(VARIANT).unwrap().is_empty());
        let (all, unreadable) = runs.all_of_chapter("test", "ch01").unwrap();
        assert_eq!(all.len(), 1);
        assert!(unreadable.is_empty());
        let broken = folder.path().join("runs/send/20261101-000000");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("test-ch01.json"), "{").unwrap();
        let (listed, unreadable) = runs.all_of_chapter("test", "ch01").unwrap();
        assert_eq!(listed, all, "a broken run hides no other");
        assert!(unreadable[0].starts_with("send/20261101-000000: "));
        assert_eq!((all[0].0.as_str(), &all[0].1), (sent.run.as_str(), &saved));
    }
}
