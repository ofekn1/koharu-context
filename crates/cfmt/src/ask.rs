//! Ask: a chat about a few lines whose English came out wrong, most often a joke, a pun or
//! wordplay a few bubbles long, or a line that reads too literally. It replaced Ask again,
//! which asked once for versions only.
//!
//! An ask has its lines in reading order, each a Rewrite line the model may give new English for or
//! a Context line that goes along so it knows the scene, and two switches: the series text and the
//! page. Every call sends the setup as Koharu holds it then (the lines' Japanese, tags and English
//! now, the characters and terms that come up in them and the pinned ones, the series' own text
//! and the Rewrite lines' pages as images when their switches are on), then the thread. So a line
//! added since, or a version written, is in the next call, and a page that goes, goes every call.
//! The page is for what the art shows, which no tag holds: a sign, a gag, a face. It goes only to a
//! model that reads images ([`crate::llm::ReadsImages`]); another gets the ask without it.
//!
//! A reply is prose, as in a chat, and may end with a `<versions>` block: a JSON array of versions,
//! each an object from Rewrite line ID to English. Only whole versions are kept. The prompts are
//! Send's, with their sentences on what's sent and what's asked changed, built here from whichever
//! of [`send::PROMPTS`] the ask goes out on. A change to Send's prompts then fails loudly here, and
//! no ask describes tags its lines don't carry. They're the fork's alone and have no parity fixture:
//! the user's tool, used at their judgement rather than measured in the harness.
//!
//! Each reply is a run of its own variant (`ask`, `ask@<model>`), listing the Rewrite lines with no
//! English, so its call log keeps the calls. Using a version gives that run the version's English
//! and writes it as Write does, line by line. Write never lists it: it lists only whole-chapter
//! runs ([`send::whole_chapter`]). The asks themselves are kept per chapter in the series' `asks`
//! folder, for Earlier asks.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Instant,
};

use anyhow::{Context as _, Result, bail};
use koharu_scene::{EntityId, Revision};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    contract::{
        CallInputs, Chat, ChatRequest, Line, Message, PageImage, Prompt, REASONING_ROOM,
        ReplyFormat,
    },
    llm::{BudgetExceeded, Estimate, ModelInfo, PAGE_IMAGE_TOKENS, estimate_message_tokens},
    runs::{BlockTranslation, ChapterTranslation, RunLog, Runs, split_ref, write_json},
    send::{self, Chapter, ChapterBlock, Control, SendModel, replaced},
    series::Series,
};

/// An ask's runs, before their model.
pub const VARIANT: &str = "ask";
/// The folder in a series' own folder that keeps its asks, a folder per chapter.
pub const ASKS: &str = "asks";

/// `base`, Send's prompt, turned into a chat about a few of the lines it sent.
fn ask_prompt(base: &Prompt, id: &'static str) -> Prompt {
    let system = replaced(
        base.system,
        "You get Japanese text from a manga as numbered lines, in reading order and grouped by page.",
        "The person translating the series asks you about a few lines of a manga chapter, often \
because their English misses a joke, a pun or wordplay, or reads too literally. You get those lines \
as numbered lines, in reading order and grouped by page, each with the English it has now under it. \
Some are rewrite lines, the ones the person may want new English for; the others are context, there \
so you know the scene. Every question in the chat is about these lines, as they are in the first \
message.",
    );
    let system = replaced(
        &system,
        "\nRules:\n",
        "\nAnswer as in a chat with a fellow translator: plainly, in English, as briefly as the \
question allows, and in plain text, since the reply isn't shown as Markdown. When the person asks for new English, or new English is the useful answer, explain \
first, then end the reply with the versions in a <versions> block. Give as many versions as they \
ask for, else one to three, each a real choice in wording or tone that a published edition could \
print. Never write new English for a context line.\n\nRules for the English in a version:\n",
    );
    let system = replaced(
        &system,
        "- Translate every line into its own entry, keyed by its ID.",
        "- Give every rewrite line its own entry, keyed by its ID, and no context line.",
    );
    let system = replaced(
        &system,
        "- Reply with only a JSON object that maps every line ID to its English translation as a \
string, using exactly the IDs given. No notes, comments or Markdown.",
        "- The <versions> block holds only a JSON array with one object per version, each mapping \
every rewrite line's ID to its English as a string.",
    );
    let system = replaced(
        &system,
        "Example reply for lines 3-1 and 3-2:\n{\"3-1\": \"You actually came?!\", \"3-2\": \"Of course \
I did.\"}",
        "Example of the block for rewrite lines 3-1 and 3-2, two versions:\n<versions>\n[{\"3-1\": \
\"You actually came?!\", \"3-2\": \"Of course I did.\"}, {\"3-1\": \"You showed up?!\", \"3-2\": \
\"Like I'd miss it.\"}]\n</versions>",
    );
    Prompt {
        id,
        version: "1",
        system: Box::leak(system.into_boxed_str()),
        repair: REPAIR,
    }
}

/// Asked once when a reply's `<versions>` block can't be used.
const REPAIR: &str = "\
The <versions> block in your reply couldn't be used ({problems}). Reply with only the <versions> \
block again: a JSON array with one object per version, each mapping every one of these line IDs to \
its English:\n\
\n\
{lines}";

/// Ask's prompts, one from each of [`send::PROMPTS`], in its order.
pub static PROMPTS: LazyLock<[Prompt; 4]> = LazyLock::new(|| {
    const IDS: [&str; 4] = [
        "ask",
        "ask-about-style",
        "ask-glossary",
        "ask-glossary-about-style",
    ];
    std::array::from_fn(|n| ask_prompt(&send::PROMPTS[n], IDS[n]))
});

/// A line in an ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct AskLine {
    /// Its text layer: what the editor selects.
    pub layer: EntityId,
    /// The model may give it new English. Else it's context.
    pub rewrite: bool,
}

/// What an ask sends besides the thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Setup {
    /// In reading order.
    pub lines: Vec<AskLine>,
    /// The series' summary, translation notes and style rules go out.
    pub series_text: bool,
    /// The Rewrite lines' pages go out as images, with the first message, to a model that reads
    /// them. Asks saved before it had the switch load with it off.
    #[serde(default)]
    pub page_image: bool,
}

/// A version's English for one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct VersionLine {
    pub layer: EntityId,
    /// Its ID in the chapter when the version was given, as in `7-2`.
    pub id: String,
    pub english: String,
}

/// One turn of an ask's thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Turn {
    Asked {
        text: String,
        /// The pages whose images went with it. Asks saved before the page switch load with none.
        #[serde(default)]
        pages: Vec<u32>,
        at: String,
    },
    Replied {
        /// The reply without its `<versions>` block.
        text: String,
        /// Its whole versions, each with English for every Rewrite line it was asked about.
        versions: Vec<Vec<VersionLine>>,
        /// The reply as the model gave it, which the next call sends back.
        raw: String,
        model: SendModel,
        /// `<variant>/<run id>`: its calls, and the English of the version used.
        run: String,
        cost_usd: Option<f64>,
        seconds: f64,
        at: String,
    },
    /// The setup changed after the thread started; it's the new one.
    Changed { setup: Setup, at: String },
    /// A version written into Koharu, as one undo step.
    Wrote {
        /// The [`Turn::Replied`] it came from, by its place in the thread.
        #[specta(type = f64)]
        reply: usize,
        /// Its place among that reply's versions.
        #[specta(type = f64)]
        version: usize,
        /// The user changed it first.
        edited: bool,
        english: Vec<VersionLine>,
        /// The history revision the write ends at, for its Undo.
        revision: Revision,
        undone: bool,
        at: String,
    },
}

/// One ask about lines of a chapter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct Ask {
    /// When it began, as a run's ID is: `20261119-142200`.
    pub id: String,
    pub series: String,
    pub chapter: String,
    pub setup: Setup,
    pub turns: Vec<Turn>,
}

impl Ask {
    /// The [`Turn::Replied`] at `reply`.
    fn reply(&self, reply: usize) -> Result<(&str, &[Vec<VersionLine>])> {
        match self.turns.get(reply) {
            Some(Turn::Replied { run, versions, .. }) => Ok((run, versions)),
            _ => bail!("{} has no reply at {reply}", self.id),
        }
    }
}

/// A line of an ask as Koharu holds it now.
#[derive(Clone, Debug, Serialize, Type)]
pub struct AskedLine {
    pub layer: EntityId,
    /// Its ID in the chapter, as in `7-2`.
    pub id: String,
    pub page: u32,
    pub japanese: String,
    /// The English it holds now.
    pub english: Option<String>,
    pub rewrite: bool,
}

/// An ask's lines as Koharu holds them now, and what goes out with them.
#[derive(Clone, Debug)]
pub struct Prepared {
    pub lines: Vec<AskedLine>,
    /// The sent lines just before and after the ask's, for its *Add the line before* and *after*.
    pub before: Option<EntityId>,
    pub after: Option<EntityId>,
    /// The IDs of the characters and terms it sends, in the series' order: those that come up in
    /// its lines, and the pinned ones.
    pub glossary: Vec<String>,
    prompt: &'static Prompt,
    /// How the first message opens: the series' text, its notes and the lines.
    opening: String,
    /// The Rewrite lines as the contract numbers them, and their blocks.
    rewrite: Vec<(Line, ChapterBlock)>,
    /// The Rewrite lines' pages, in reading order.
    pages: Vec<u32>,
    /// Their images, once [`Prepared::attach_pages`] gave them: they go with the first message.
    images: Vec<PageImage>,
    series: String,
    chapter: String,
}

/// What the next question should cost, and how much of it is the pages' images.
#[derive(Clone, Debug, Serialize, Type)]
pub struct AskEstimate {
    pub estimate: Estimate,
    /// None when no page goes, and for an unpriced model.
    pub pages_usd: Option<f64>,
}

/// The images of `pages` (numbered from 1, as the lines number them) as `snapshot` holds them:
/// the page as imported, with its Japanese, not the cleaned and lettered one. The scene is what
/// the model needs, and the lines' English is in the message already.
pub async fn page_images(
    snapshot: &koharu_scene::Snapshot,
    pages: &[u32],
) -> Result<Vec<PageImage>> {
    let source = koharu_scene::AssetRole::new("source")?;
    let all = snapshot.pages().collect::<Vec<_>>();
    let mut images = Vec::new();
    for &number in pages {
        let page = all
            .get((number as usize).saturating_sub(1))
            .with_context(|| format!("the chapter has no page {number}"))?;
        let asset = snapshot
            .asset(page.id(), &source)?
            .with_context(|| format!("page {number} has no image"))?;
        let bytes = snapshot.read_blob(asset.blob).await?;
        images.push(tokio::task::spawn_blocking(move || PageImage::new(number, &bytes)).await??);
    }
    Ok(images)
}

/// The lines, each with the English Koharu holds under it.
fn with_english(lines: &[(Line, &ChapterBlock)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut page = None;
    for (line, block) in lines {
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
        let english = block
            .held
            .as_ref()
            .map(|held| held.text.trim())
            .filter(|text| !text.is_empty())
            .unwrap_or("(none yet)");
        out.push(format!("English now: {english}"));
    }
    out.join("\n")
}

/// `setup`'s lines of the chapter `chapter` made of `blocks`, as Koharu holds them now. Its lines
/// keep their numbers in the whole chapter, so a line has the ID it has in Send's runs. Lines that
/// are gone, or that Send doesn't translate, are left out.
pub fn prepare(
    series: &Series,
    chapter: &str,
    blocks: &[ChapterBlock],
    whos_who: bool,
    setup: &Setup,
) -> Result<Prepared> {
    let roles = setup
        .lines
        .iter()
        .map(|line| (line.layer, line.rewrite))
        .collect::<BTreeMap<_, _>>();
    let asked_blocks = blocks
        .iter()
        .filter(|block| block.goes_out() && roles.contains_key(&block.layer))
        .cloned()
        .collect::<Vec<_>>();
    if asked_blocks.is_empty() {
        bail!(
            "select a line Send translates first: not_text and Translate-off lines aren't sent, nor lines with no Japanese"
        );
    }
    let mut series = series.clone();
    series.send_series_text = setup.series_text;
    let whole = Chapter::new(
        &series,
        &send::needed(&series, &asked_blocks),
        chapter,
        blocks,
        whos_who,
    );
    let asked = whole
        .lines
        .iter()
        .zip(&whole.sent)
        .enumerate()
        .filter(|(_, (_, block))| roles.contains_key(&block.layer))
        .collect::<Vec<_>>();
    let rewrite = asked
        .iter()
        .filter(|(_, (_, block))| roles[&block.layer])
        .map(|(_, (line, block))| ((*line).clone(), (*block).clone()))
        .collect::<Vec<_>>();
    if rewrite.is_empty() {
        bail!("set at least one line to Rewrite");
    }
    let first = asked.first().map(|(n, _)| *n).expect("asked isn't empty");
    let last = asked.last().map(|(n, _)| *n).expect("asked isn't empty");
    let lines = asked
        .iter()
        .map(|(_, (line, block))| AskedLine {
            layer: block.layer,
            id: line.id.clone(),
            page: line.page,
            japanese: block.source.clone(),
            english: block.held.as_ref().map(|held| held.text.clone()),
            rewrite: roles[&block.layer],
        })
        .collect::<Vec<_>>();
    let shown = asked
        .iter()
        .map(|(_, (line, block))| ((*line).clone(), *block))
        .collect::<Vec<_>>();
    let ids = |rewrite: bool| {
        lines
            .iter()
            .filter(|line| line.rewrite == rewrite)
            .map(|line| line.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let context = ids(false);
    let opening = format!(
        "{}The series notes:\n\n{}\n\n{} line{} from a manga chapter, each with its English now:\n\n{}\
\n\nRewrite lines: {}.{}",
        whole.about,
        whole.notes,
        lines.len(),
        if lines.len() == 1 { "" } else { "s" },
        with_english(&shown),
        ids(true),
        if context.is_empty() {
            String::new()
        } else {
            format!(" Context only: {context}.")
        },
    );
    let mut pages = rewrite
        .iter()
        .map(|(line, _)| line.page)
        .collect::<Vec<_>>();
    pages.dedup();
    let n = send::VARIANTS
        .iter()
        .position(|kind| *kind == whole.kind)
        .expect("Chapter::new picks one of Send's variants");
    Ok(Prepared {
        before: first
            .checked_sub(1)
            .and_then(|n| whole.sent.get(n))
            .map(|block| block.layer),
        after: whole.sent.get(last + 1).map(|block| block.layer),
        lines,
        glossary: whole.glossary,
        prompt: &PROMPTS[n],
        opening,
        rewrite,
        pages,
        images: Vec::new(),
        series: whole.series,
        chapter: whole.chapter,
    })
}

impl Prepared {
    /// The Rewrite lines' pages, whose images go out with the page switch on.
    pub fn pages(&self) -> &[u32] {
        &self.pages
    }

    /// Sends `images`, the pages' ([`page_images`]), with every call's first message. Only for a
    /// setup with the page switch on and a model that reads images.
    pub fn attach_pages(&mut self, images: Vec<PageImage>) {
        self.images = images;
    }

    /// Every message a call sends: the prompt, the setup with the first question, then the thread,
    /// and `next`. A version written or a change to the setup goes along as a note before the
    /// question after it. The pages' images, when attached, go with the first message, as the
    /// setup does: so every call sends them.
    pub fn messages(&self, turns: &[Turn], next: &str) -> Vec<Message> {
        let mut messages = Vec::new();
        let mut notes = Vec::<String>::new();
        let question = |messages: &mut Vec<Message>, notes: &mut Vec<String>, text: &str| {
            let mut content = String::new();
            let first = messages.is_empty();
            if first {
                content.push_str(&self.opening);
                content.push_str("\n\n");
            }
            for note in notes.drain(..) {
                content.push_str(&format!("({note})\n\n"));
            }
            content.push_str(text);
            let mut message = Message::new("user", content);
            if first {
                message.images = self.images.clone();
            }
            messages.push(message);
        };
        for turn in turns {
            match turn {
                Turn::Asked { text, .. } => question(&mut messages, &mut notes, text),
                Turn::Replied { raw, .. } => messages.push(Message::new("assistant", raw.clone())),
                Turn::Changed { .. } => notes.push(
                    "I changed what you get with the lines: the first message above is as it is \
now."
                        .to_owned(),
                ),
                Turn::Wrote {
                    version,
                    edited,
                    english,
                    undone,
                    ..
                } => {
                    let lines = english
                        .iter()
                        .map(|line| format!("[{}] {}", line.id, line.english))
                        .collect::<Vec<_>>()
                        .join("; ");
                    notes.push(if *edited {
                        format!("I edited version {} and used it: {lines}", version + 1)
                    } else {
                        format!("I used version {}: {lines}", version + 1)
                    });
                    if *undone {
                        notes.push(format!("Then I undid version {}.", version + 1));
                    }
                }
            }
        }
        question(&mut messages, &mut notes, next);
        self.prompt
            .opening("")
            .into_iter()
            .filter(|message| message.role == "system")
            .chain(messages)
            .collect()
    }

    /// The reply's rough size: a few hundred tokens of prose and three versions of the Rewrite
    /// lines.
    fn expected_output_tokens(&self) -> u64 {
        let lines = self
            .rewrite
            .iter()
            .map(|(line, _)| line.clone())
            .collect::<Vec<_>>();
        400 + 3 * crate::contract::expected_output_tokens(&lines)
    }

    /// What asking `next` after `turns` on `model` should cost before a repair: one call, with
    /// room for reasoning, and the text's count corrected by the series' past runs on the model.
    /// With `pages`, the pages' images go too, whether attached yet or not, so an estimate needn't
    /// make them.
    #[allow(clippy::too_many_arguments)]
    pub fn estimate(
        &self,
        turns: &[Turn],
        next: &str,
        info: &ModelInfo,
        model: &SendModel,
        runs: &Runs,
        pages: bool,
    ) -> Result<AskEstimate> {
        let correction = runs.input_correction(&model.id())?;
        let mut messages = self.messages(turns, next);
        for message in &mut messages {
            message.images.clear();
        }
        let counted = estimate_message_tokens(&messages);
        let image_tokens = if pages {
            PAGE_IMAGE_TOKENS * self.pages.len() as u64
        } else {
            0
        };
        // The correction is worked out from Send's calls, which are text alone.
        let input_tokens = correction
            .as_ref()
            .map_or(counted, |correction| correction.apply(counted))
            + image_tokens;
        let output_tokens =
            info.with_reasoning(self.expected_output_tokens(), model.effort.as_deref());
        Ok(AskEstimate {
            estimate: Estimate {
                calls: 1,
                input_tokens,
                output_tokens,
                cost_usd: info.cost(input_tokens, output_tokens),
                models: [info.model.clone()].into(),
                correction,
                unpriced: info.unpriced.clone(),
            },
            pages_usd: (pages && info.unpriced.is_none()).then(|| info.cost(image_tokens, 0)),
        })
    }

    fn inputs(&self) -> CallInputs {
        CallInputs {
            series: self.series.clone(),
            chapter: self.chapter.clone(),
            pages: self.pages.clone(),
            lines: self
                .rewrite
                .iter()
                .map(|(line, _)| (line.id.clone(), line.block_id.clone()))
                .collect(),
        }
    }
}

/// A reply split into its prose and its versions, each in the Rewrite lines' order.
#[derive(Debug, PartialEq)]
struct Parsed {
    text: String,
    versions: Vec<Vec<String>>,
    /// Why a `<versions>` block that's there gave no whole version.
    problem: Option<String>,
}

/// `reply` without a reasoning model's `<think>` block.
fn without_thinking(reply: &str) -> &str {
    match reply.find("</think>") {
        Some(end) if reply.trim_start().starts_with("<think>") => &reply[end + "</think>".len()..],
        _ => reply,
    }
}

/// `reply`'s prose and the whole versions of its last `<versions>` block, for the Rewrite lines
/// `ids`. A version that leaves a line out, or gives it no English, is left out.
fn parse(reply: &str, ids: &[&str]) -> Parsed {
    let reply = without_thinking(reply);
    let Some(start) = reply.rfind("<versions>") else {
        return Parsed {
            text: reply.trim().to_owned(),
            versions: Vec::new(),
            problem: None,
        };
    };
    let rest = &reply[start + "<versions>".len()..];
    let (block, after) = rest.split_once("</versions>").unwrap_or((rest, ""));
    let text = [reply[..start].trim(), after.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let block = block.trim();
    let block = block
        .strip_prefix("```json")
        .or_else(|| block.strip_prefix("```"))
        .unwrap_or(block);
    let block = block.strip_suffix("```").unwrap_or(block).trim();
    let found = match serde_json::from_str::<serde_json::Value>(block) {
        Ok(serde_json::Value::Array(items)) => items,
        Ok(object @ serde_json::Value::Object(_)) => vec![object],
        _ => {
            return Parsed {
                text,
                versions: Vec::new(),
                problem: Some("it isn't a JSON array of objects".to_owned()),
            };
        }
    };
    let mut problems = Vec::new();
    let versions = found
        .iter()
        .enumerate()
        .filter_map(|(n, version)| {
            let english = ids
                .iter()
                .map(|id| {
                    version
                        .get(id)
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|english| !english.is_empty())
                        .map(str::to_owned)
                        .ok_or(*id)
                })
                .collect::<std::result::Result<Vec<_>, _>>();
            english
                .map_err(|id| problems.push(format!("version {} has no English for {id}", n + 1)))
                .ok()
        })
        .collect::<Vec<_>>();
    Parsed {
        text,
        problem: (versions.is_empty()).then(|| {
            if problems.is_empty() {
                "it has no version".to_owned()
            } else {
                problems.join("; ")
            }
        }),
        versions,
    }
}

/// Asks `model` `question` about `ask`'s lines (made ready by [`prepare`]), after its thread, and
/// adds the question and the reply to the thread. On OpenRouter and on a hosted API's key it costs
/// money: refused before any call if the estimate is over `cap_usd`, and stopped by the client's budget.
/// `control` can stop it. A reply whose `<versions>` block can't be used is asked once for the
/// block again. The reply's run is saved with no English, and every call in its log.
#[allow(clippy::too_many_arguments)]
pub async fn reply(
    client: &mut impl Chat,
    info: &ModelInfo,
    model: &SendModel,
    cap_usd: f64,
    runs: &Runs,
    prepared: &Prepared,
    ask: &mut Ask,
    question: &str,
    control: &Control,
) -> Result<()> {
    let question = question.trim();
    if question.is_empty() {
        bail!("ask something first");
    }
    let estimate = prepared
        .estimate(
            &ask.turns,
            question,
            info,
            model,
            runs,
            !prepared.images.is_empty(),
        )?
        .estimate;
    if estimate.cost_usd > cap_usd {
        return Err(BudgetExceeded(format!(
            "the estimate (${:.4}) is over the ${cap_usd:.2} cap",
            estimate.cost_usd
        ))
        .into());
    }
    let variant = model.variant(VARIANT);
    let run_id = runs.new_run(&variant)?;
    let run = format!("{variant}/{run_id}");
    let (series, chapter) = (prepared.series.as_str(), prepared.chapter.as_str());
    let mut run_log = RunLog::new(|log| {
        runs.save_call_log(&variant, &run_id, series, chapter, log)?;
        control.count_call();
        Ok(())
    });
    let started = Instant::now();
    let ids = prepared
        .rewrite
        .iter()
        .map(|(line, _)| line.id.as_str())
        .collect::<Vec<_>>();
    let id = model.id();
    let expected = prepared.expected_output_tokens();
    let calls = async {
        let mut messages = prepared.messages(&ask.turns, question);
        let mut parsed: Option<(String, Parsed)> = None;
        for attempt in 1..=2 {
            let result = client
                .chat(ChatRequest {
                    model: &id,
                    effort: model.effort.as_deref(),
                    messages: &messages,
                    prompt: prepared.prompt,
                    stage: "ask",
                    attempt,
                    expected_output_tokens: expected,
                    max_tokens: 3 * expected + REASONING_ROOM,
                    reply: ReplyFormat::Text,
                    inputs: prepared.inputs(),
                })
                .await?;
            let cut_off = result.log.finish_reason.as_deref() == Some("length");
            run_log.add(result.log)?;
            let found = result.text.as_deref().map(|text| parse(text, &ids));
            let Some((text, found)) = result.text.zip(found).filter(|(_, found)| {
                !found.text.is_empty() || !found.versions.is_empty() || found.problem.is_some()
            }) else {
                if cut_off {
                    bail!(
                        "the model ran out of room before it answered, most often by thinking too long: on this PC, load it with more context. The call is in {run}'s run log"
                    );
                }
                if let Some(error) = &run_log.error {
                    bail!("{error}. The call is in {run}'s run log");
                }
                bail!("the model gave no answer: the call is in {run}'s run log");
            };
            parsed = Some(match parsed {
                // The repair asked for the block alone: the first reply's prose stays.
                Some((_, first)) => (
                    format!(
                        "{}

{}",
                        first.text,
                        without_thinking(&text).trim()
                    ),
                    Parsed {
                        versions: found.versions,
                        problem: found.problem,
                        ..first
                    },
                ),
                None => (text.clone(), found),
            });
            let Some((
                _,
                Parsed {
                    problem: Some(problem),
                    ..
                },
            )) = &parsed
            else {
                break;
            };
            messages.push(Message::new("assistant", text));
            messages.push(Message::new(
                "user",
                prepared.prompt.repair(problem, &ids.join("\n")),
            ));
        }
        Ok(parsed.expect("at least one call"))
    };
    let answered = tokio::select! {
        out = calls => Some(out),
        () = control.stopped() => None,
    };
    let (raw, parsed) = match answered {
        Some(Ok(out)) => out,
        Some(Err(error)) => {
            runs.discard_if_empty(&variant, &run_id);
            return Err(error);
        }
        None => {
            runs.discard_if_empty(&variant, &run_id);
            bail!("Ask was stopped. Any call that ended is in {run}'s run log");
        }
    };
    let seconds = (started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0;
    let translation = ChapterTranslation {
        variant: variant.clone(),
        series: series.to_owned(),
        chapter: chapter.to_owned(),
        created_at: crate::runs::now(),
        blocks: prepared
            .rewrite
            .iter()
            .map(|(_, block)| {
                BlockTranslation::new(block.content.to_string(), Some(block.source.clone()), None)
            })
            .collect(),
        calls: run_log.records,
        wall_seconds: Some(seconds),
        uses_labels: Vec::new(),
        glossary: Some(prepared.glossary.clone()),
    };
    runs.save(&run_id, &translation)?;
    let at = crate::runs::now().to_rfc3339();
    ask.turns.push(Turn::Asked {
        text: question.to_owned(),
        pages: prepared.images.iter().map(|image| image.page).collect(),
        at: at.clone(),
    });
    ask.turns.push(Turn::Replied {
        text: parsed.text,
        versions: parsed
            .versions
            .into_iter()
            .map(|version| {
                prepared
                    .rewrite
                    .iter()
                    .zip(version)
                    .map(|((line, block), english)| VersionLine {
                        layer: block.layer,
                        id: line.id.clone(),
                        english,
                    })
                    .collect()
            })
            .collect(),
        raw,
        model: model.clone(),
        run,
        cost_usd: translation.cost_usd(),
        seconds,
        at,
    });
    Ok(())
}

/// Gives the run of `ask`'s reply at `reply` the English in `english`, so writing the run writes
/// it, and returns the run. `english` is one of the reply's versions, or one the user edited: a line
/// each of the Rewrite lines it was asked about, in their order. `blocks` are the chapter's, to find
/// each line's block.
pub fn give_run(
    runs: &Runs,
    ask: &Ask,
    reply: usize,
    english: &[VersionLine],
    blocks: &[ChapterBlock],
) -> Result<String> {
    let (run, _) = ask.reply(reply)?;
    let (variant, run_id) = split_ref(run)?;
    let mut translation = runs.load(variant, run_id, &ask.series, &ask.chapter)?;
    let by_content = english
        .iter()
        .map(|line| {
            let block = blocks
                .iter()
                .find(|block| block.layer == line.layer)
                .with_context(|| format!("{} is no longer in the chapter", line.id))?;
            let text = line.english.trim();
            if text.is_empty() {
                bail!("give {} some English first", line.id);
            }
            Ok((block.content.to_string(), text.to_owned()))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    for block in &mut translation.blocks {
        block.translation = by_content.get(&block.id).cloned();
    }
    if translation.translated() != by_content.len() {
        bail!("{run} wasn't asked about every line of this version");
    }
    runs.save(run_id, &translation)?;
    Ok(run.to_owned())
}

/// What Earlier asks lists of an ask.
#[derive(Clone, Debug, Serialize, Type)]
pub struct AskSummary {
    pub id: String,
    /// Its Rewrite lines still in the chapter.
    #[specta(type = f64)]
    pub lines: usize,
    pub pages: Vec<u32>,
    /// When its thread last changed.
    pub at: String,
    pub first_question: Option<String>,
    /// The last version written and not undone, from 1.
    #[specta(type = Option<f64>)]
    pub wrote: Option<usize>,
}

impl Ask {
    /// Its summary, with its lines' pages as `blocks` have them.
    pub fn summary(&self, blocks: &[ChapterBlock]) -> AskSummary {
        let rewrite = self
            .setup
            .lines
            .iter()
            .filter(|line| line.rewrite)
            .filter_map(|line| blocks.iter().find(|block| block.layer == line.layer))
            .collect::<Vec<_>>();
        let mut pages = rewrite.iter().map(|block| block.page).collect::<Vec<_>>();
        pages.sort_unstable();
        pages.dedup();
        let at = self
            .turns
            .iter()
            .rev()
            .map(|turn| match turn {
                Turn::Asked { at, .. }
                | Turn::Replied { at, .. }
                | Turn::Changed { at, .. }
                | Turn::Wrote { at, .. } => at.clone(),
            })
            .next()
            .unwrap_or_default();
        AskSummary {
            id: self.id.clone(),
            lines: rewrite.len(),
            pages,
            at,
            first_question: self.turns.iter().find_map(|turn| match turn {
                Turn::Asked { text, .. } => Some(text.clone()),
                _ => None,
            }),
            wrote: self.turns.iter().rev().find_map(|turn| match turn {
                Turn::Wrote {
                    version, undone, ..
                } if !undone => Some(version + 1),
                _ => None,
            }),
        }
    }

    /// Takes `setup` in place of its own. Once the thread has started, the change is a turn.
    pub fn set_setup(&mut self, setup: Setup) {
        if setup == self.setup {
            return;
        }
        if !self.turns.is_empty() {
            self.turns.push(Turn::Changed {
                setup: setup.clone(),
                at: crate::runs::now().to_rfc3339(),
            });
        }
        self.setup = setup;
    }

    /// Records that `english`, the reply at `reply`'s version `version` as the user used it, was
    /// written at `revision`.
    pub fn wrote(
        &mut self,
        reply: usize,
        version: usize,
        english: Vec<VersionLine>,
        revision: Revision,
    ) -> Result<()> {
        let (_, versions) = self.reply(reply)?;
        let given = versions
            .get(version)
            .with_context(|| format!("the reply at {reply} has no version {}", version + 1))?;
        let edited = *given != english;
        self.turns.push(Turn::Wrote {
            reply,
            version,
            edited,
            english,
            revision,
            undone: false,
            at: crate::runs::now().to_rfc3339(),
        });
        Ok(())
    }

    /// Marks the write at `turn` as undone.
    pub fn undone(&mut self, turn: usize) -> Result<()> {
        match self.turns.get_mut(turn) {
            Some(Turn::Wrote { undone, .. }) => {
                *undone = true;
                Ok(())
            }
            _ => bail!("{} wrote nothing at {turn}", self.id),
        }
    }
}

/// A series' asks.
#[derive(Clone, Debug)]
pub struct Asks {
    root: PathBuf,
}

impl Asks {
    pub fn new(series_dir: &Path) -> Self {
        Self {
            root: series_dir.join(ASKS),
        }
    }

    fn dir(&self, chapter: &str) -> PathBuf {
        self.root.join(chapter)
    }

    fn path(&self, chapter: &str, id: &str) -> Result<PathBuf> {
        let valid = id.len() >= 15 && id.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-');
        if !valid {
            bail!("{id:?} isn't an ask's ID");
        }
        Ok(self.dir(chapter).join(format!("{id}.json")))
    }

    /// A new ask of `series`' chapter `chapter`, not saved yet: its ID the UTC time, with `-2`,
    /// `-3` and on for asks in the same second.
    pub fn new_ask(&self, series: &str, chapter: &str, setup: Setup) -> Result<Ask> {
        let base = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let mut id = base.clone();
        let mut n = 1;
        while self.path(chapter, &id)?.exists() {
            n += 1;
            id = format!("{base}-{n}");
        }
        Ok(Ask {
            id,
            series: series.to_owned(),
            chapter: chapter.to_owned(),
            setup,
            turns: Vec::new(),
        })
    }

    pub fn load(&self, chapter: &str, id: &str) -> Result<Ask> {
        let path = self.path(chapter, id)?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} is invalid", path.display()))
    }

    pub fn save(&self, ask: &Ask) -> Result<()> {
        write_json(&self.path(&ask.chapter, &ask.id)?, ask)
    }

    /// The chapter's asks, newest first. One whose file doesn't load is left out.
    pub fn of_chapter(&self, chapter: &str) -> Result<Vec<Ask>> {
        let Ok(entries) = std::fs::read_dir(self.dir(chapter)) else {
            return Ok(Vec::new());
        };
        let mut ids = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.strip_suffix(".json").map(str::to_owned)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        ids.reverse();
        Ok(ids
            .iter()
            .filter_map(|id| self.load(chapter, id).ok())
            .collect())
    }

    /// Moves the chapter's asks to the Recycle Bin, with the chapter's runs.
    pub fn trash_chapter(&self, chapter: &str) -> Result<()> {
        let dir = self.dir(chapter);
        if dir.exists() {
            trash::delete(&dir).with_context(|| format!("failed to trash {}", dir.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::send::{
        Held,
        tests::{BUSY, Down, Replies, block, info, series},
    };

    fn held(mut block: ChapterBlock, text: &str) -> ChapterBlock {
        block.held = Some(Held {
            text: text.to_owned(),
            typed: false,
            run: Some("send/20261112-090000".into()),
            agent: false,
        });
        block
    }

    fn setup(blocks: &[ChapterBlock], rewrite: &[usize]) -> Setup {
        Setup {
            lines: blocks
                .iter()
                .enumerate()
                .map(|(n, block)| AskLine {
                    layer: block.layer,
                    rewrite: rewrite.contains(&n),
                })
                .collect(),
            series_text: false,
            page_image: false,
        }
    }

    #[test]
    fn the_page_goes_with_the_first_message_of_every_call_and_counts_in_the_estimate() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let blocks = [
            held(block(1, "トモ！", None), "Tomo!"),
            held(block(2, "はい", None), "Yes"),
        ];
        let mut prepared =
            prepare(&series(), "ch01", &blocks, true, &setup(&blocks, &[1])).unwrap();
        assert_eq!(prepared.pages(), [2]);
        let model = SendModel::default();
        let without = prepared
            .estimate(&[], "Why?", &info(), &model, &runs, false)
            .unwrap();
        assert_eq!(without.pages_usd, None);
        let with = prepared
            .estimate(&[], "Why?", &info(), &model, &runs, true)
            .unwrap();
        assert_eq!(
            with.estimate.input_tokens,
            without.estimate.input_tokens + PAGE_IMAGE_TOKENS
        );
        let page = with.pages_usd.unwrap();
        assert!((with.estimate.cost_usd - without.estimate.cost_usd - page).abs() < 1e-12);

        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(2000, 2800)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let image = PageImage::new(2, &png).unwrap();
        assert_eq!((image.width, image.height), (914, 1280));
        prepared.attach_pages(vec![image]);
        let turns = [
            Turn::Asked {
                text: "Why?".into(),
                pages: vec![2],
                at: String::new(),
            },
            Turn::Replied {
                text: "Because.".into(),
                versions: Vec::new(),
                raw: "Because.".into(),
                model: model.clone(),
                run: "ask/1".into(),
                cost_usd: None,
                seconds: 1.0,
                at: String::new(),
            },
        ];
        let messages = prepared.messages(&turns, "And?");
        let images = messages
            .iter()
            .map(|message| message.images.len())
            .collect::<Vec<_>>();
        assert_eq!(images, [0, 1, 0, 0], "system, first question, reply, next");
        // A run log keeps which page went, not the image.
        let logged = serde_json::to_value(&messages[1]).unwrap();
        assert_eq!(
            logged["images"],
            serde_json::json!([{"page": 2, "width": 914, "height": 1280}])
        );
        // An ask saved before the switch loads with it off.
        let old: Setup = serde_json::from_str(r#"{"lines": [], "series_text": true}"#).unwrap();
        assert!(!old.page_image);
    }

    #[test]
    fn the_prompts_are_send_asked_as_a_chat() {
        for prompt in PROMPTS.iter() {
            assert!(
                prompt
                    .system
                    .contains("Before the lines come the series notes:")
            );
            assert!(prompt.system.contains("<versions>"));
            assert!(prompt.system.contains("context"));
        }
        assert_eq!(send::kind("ask@google/gemma-4-31b-it+high"), VARIANT);
        assert!(!send::whole_chapter("ask@lmstudio/qwen"));
    }

    #[test]
    fn an_ask_sends_its_lines_their_english_and_which_to_rewrite() {
        let blocks = [
            held(block(1, "キム！", None), "Kim!"),
            held(block(1, "トモだ", None), "It's Tomo"),
            held(block(2, "はい", None), "Yes"),
            held(block(3, "……", None), "..."),
        ];
        let setup = setup(&blocks[1..3], &[0]);
        let prepared = prepare(&series(), "ch01", &blocks, true, &setup).unwrap();
        assert_eq!(prepared.glossary, ["tomo"]);
        assert_eq!(prepared.before, Some(blocks[0].layer));
        assert_eq!(prepared.after, Some(blocks[3].layer));
        let ids = prepared
            .lines
            .iter()
            .map(|line| (line.id.as_str(), line.rewrite))
            .collect::<Vec<_>>();
        assert_eq!(ids, [("1-2", true), ("2-1", false)]);

        let messages = prepared.messages(&[], "Is the tone right?");
        assert_eq!(messages[0].role, "system");
        assert_eq!(messages[0].content, PROMPTS[0].system);
        let user = &messages[1].content;
        assert!(user.contains("[1-2] (dialogue) トモだ\nEnglish now: It's Tomo\n\nPage 2\n[2-1]"));
        assert!(!user.contains("キム"), "the other lines stay home");
        assert!(user.ends_with("Rewrite lines: 1-2. Context only: 2-1.\n\nIs the tone right?"));
    }

    #[test]
    fn a_reply_is_prose_with_its_whole_versions() {
        let reply = "<think>hm</think>It's a pun on 帰る.\n\n<versions>\n```json\n[{\"1-1\": \
\"Hop it!\", \"1-2\": \"Toad-ally\"}, {\"1-1\": \"Off home\"}]\n```\n</versions>";
        let parsed = parse(reply, &["1-1", "1-2"]);
        assert_eq!(parsed.text, "It's a pun on 帰る.");
        assert_eq!(parsed.versions, [["Hop it!", "Toad-ally"]]);
        assert_eq!(parsed.problem, None);

        let plain = parse("Yes, she's teasing.", &["1-1"]);
        assert_eq!(plain.text, "Yes, she's teasing.");
        assert!(plain.versions.is_empty() && plain.problem.is_none());

        let broken = parse("Try these.\n<versions>[{\"1-1\": ", &["1-1"]);
        assert_eq!(broken.text, "Try these.");
        assert!(broken.problem.is_some());
    }

    #[tokio::test]
    async fn a_failed_call_gives_its_reason_and_an_empty_reply_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let asks = Asks::new(folder.path());
        let blocks = [held(block(1, "はい", None), "Yes")];
        let setup = setup(&blocks, &[0]);
        let prepared = prepare(&series(), "ch01", &blocks, true, &setup).unwrap();
        let mut ask = asks.new_ask("test", "ch01", setup).unwrap();
        for (replies, reason) in [
            (VecDeque::new(), BUSY),
            (
                VecDeque::from([Ok(String::new())]),
                "the model gave no answer",
            ),
        ] {
            let error = reply(
                &mut Down(Replies(replies, 0)),
                &info(),
                &SendModel::default(),
                1.0,
                &runs,
                &prepared,
                &mut ask,
                "Why?",
                &Control::default(),
            )
            .await
            .unwrap_err()
            .to_string();
            assert!(error.starts_with(reason), "{error}");
            assert!(error.ends_with("'s run log"), "{error}");
        }
        assert!(ask.turns.is_empty());
    }

    #[tokio::test]
    async fn a_thread_goes_on_and_its_versions_write_through_their_run() {
        let folder = tempfile::tempdir().unwrap();
        let runs = Runs::new(folder.path());
        let asks = Asks::new(folder.path());
        let blocks = [
            held(block(1, "トモ！", None), "Tomo!"),
            held(block(1, "はい", None), "Yes"),
        ];
        let setup = setup(&blocks, &[0, 1]);
        let prepared = prepare(&series(), "ch01", &blocks, true, &setup).unwrap();
        let mut ask = asks.new_ask("test", "ch01", setup).unwrap();
        let mut model = Replies(
            VecDeque::from([
                Ok("It's a greeting.".to_owned()),
                // A broken block is asked for again, once.
                Ok("Two ways.\n<versions>[{\"1-1\": \"Tomo!!\"}]</versions>".to_owned()),
                Ok(
                    "<versions>[{\"1-1\": \"Tomo!!\", \"1-2\": \"Yeah\"}, {\"1-1\": \"Robby!\", \
\"1-2\": \"Sure\"}]</versions>"
                        .to_owned(),
                ),
            ]),
            0,
        );
        let control = Control::default();
        let model_choice = SendModel::default();
        for question in ["What is it?", "2 versions"] {
            reply(
                &mut model,
                &info(),
                &model_choice,
                1.0,
                &runs,
                &prepared,
                &mut ask,
                question,
                &control,
            )
            .await
            .unwrap();
        }
        assert_eq!(model.1, 3);
        let Turn::Replied { text, versions, .. } = &ask.turns[3] else {
            panic!("a reply");
        };
        assert_eq!(text, "Two ways.");
        assert_eq!(versions.len(), 2);
        let next = prepared.messages(&ask.turns, "And now?");
        assert_eq!(next[2].role, "assistant");
        assert_eq!(next[2].content, "It's a greeting.");

        let english = versions[1].clone();
        let run = give_run(&runs, &ask, 3, &english, &blocks).unwrap();
        let (variant, run_id) = split_ref(&run).unwrap();
        let translation = runs.load(variant, run_id, "test", "ch01").unwrap();
        let plan = crate::writeback::plan(&blocks, &run, &translation);
        let written = plan
            .write
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(written, ["Robby!", "Sure"]);
        ask.wrote(3, 1, english, Revision::new(12)).unwrap();
        assert!(matches!(
            ask.turns[4],
            Turn::Wrote {
                version: 1,
                edited: false,
                ..
            }
        ));
        assert!(
            prepared.messages(&ask.turns, "Better?")[5]
                .content
                .starts_with("(I used version 2: [1-1] Robby!; [1-2] Sure)")
        );

        asks.save(&ask).unwrap();
        let listed = asks.of_chapter("ch01").unwrap();
        assert_eq!(listed, [ask.clone()]);
        let summary = ask.summary(&blocks);
        assert_eq!(summary.first_question.as_deref(), Some("What is it?"));
        assert_eq!(summary.wrote, Some(2));
        ask.undone(4).unwrap();
        assert_eq!(ask.summary(&blocks).wrote, None);
    }
}
