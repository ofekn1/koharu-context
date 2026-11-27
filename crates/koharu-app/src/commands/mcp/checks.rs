//! The Checks group: finding the lines OCR may have misread, reading
//! them again with a second OCR engine, finding the pages whose reading order Detect guessed,
//! flagging lines for the user, and answering a check's flag *Not a problem*. The checks are `cfmt::suspect`'s and `cfmt::order`'s, and the
//! flags `cfmt::flags`'s; the second engine is [`SecondReading`]'s, which the window is to share.

use anyhow::{Context as _, Result, bail, ensure};
use cfmt::{
    agent,
    flags::{self, Check},
    order, suspect,
};
use koharu_agent::Invocation;
use koharu_desktop::Desktop;
use koharu_pipeline::OcrModel;
use koharu_scene::{Cause, EntityId, Step};
use rmcp::model::JsonObject;
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{
    Definition, Group, Kind, MOST_LINES, Outcome,
    editing::{entity, parse},
    read_lines,
};
use crate::commands::{
    ChannelExt as _,
    canvas::CanvasChannel,
    processing::Processing,
    project::CurrentProject,
    second_reading::{self, SecondReading},
};

pub(super) fn definitions() -> Vec<Definition> {
    vec![
        definition::<FindSuspectLines>(
            "find_suspect_lines",
            Kind::Read,
            "The open chapter's lines OCR may have misread, in reading order, by read_chapter's \
             page and block numbers, each with why: low_score (Detect was unsure), no_japanese, \
             empty, placeholder (a glyph or token an OCR model writes for what it can't read), \
             odd_characters (ones Japanese text doesn't use, listed), repeated (a model's loop), \
             little_text (room in the box for many more characters than it holds, at this \
             chapter's usual size), engines_disagree (a read_with reading that differs in more \
             than punctuation style), and overlaps (most of its box is inside another block's, \
             named by number and ID: likely a piece of that block's text read twice, which Send \
             would translate twice; ask the user before deleting the pieces). An answered doubt \
             doesn't come back: low_score once you or the user rewrote the Japanese, and \
             engines_disagree once the Japanese changed or you settled it with settle_readings. \
             Lines the user reviewed are left out unless reviewed=true. Each gives its second \
             readings and the flags already raised on it. Writes nothing.",
        ),
        definition::<FindOrderGuesses>(
            "find_order_guesses",
            Kind::Read,
            "The open chapter's pages where Detect's reading order was a guess: bubbles or lines \
             no gutter separated, so Detect read them top edge first. Each page gives its groups \
             of blocks, by read_chapter's numbers and IDs, in the order Detect put them. Detect's \
             own order can be wrong only inside these groups, so to check a chapter's reading \
             order, view only the pages listed here (view_page with boxes=true) and fix a page \
             with set_reading_order; don't view the others for their order. A block the user \
             drew is in no group. Writes nothing.",
        ),
        definition::<ReadWith>(
            "read_with",
            Kind::Read,
            "Read lines again with another OCR engine than the one that read them, for a second \
             opinion. Best first, as measured on the fork's test chapter: manga_ocr_ar, \
             hayai_v2_7, manga_ocr, hayai, paddleocr_vl, baberu; take the first that didn't read \
             the lines, which is refused. Writes nothing: each line's reading is \
             given beside its Japanese, with whether they agree, and kept for \
             find_suspect_lines. The first call loads the engine on the GPU beside the \
             pipeline's models, which can take a minute; it stays loaded for the next calls \
             until unload (every model Koharu loaded) or unload_engine (this engine alone, \
             there when the Pipeline tools are off), so call one when done. Give elements or \
             pages, at most 200 lines a call.",
        ),
        definition::<SettleReadings>(
            "settle_readings",
            Kind::Read,
            "Say you looked at these lines (view_block) and their Japanese is right as it is, so \
             their second readings stop counting as engines_disagree in find_suspect_lines. \
             Holds until a line's Japanese or box changes. It doesn't mark a line reviewed, \
             which stays the user's, and writes nothing to the chapter.",
        ),
        definition::<NoArguments>(
            "unload_engine",
            Kind::Read,
            "Free the GPU memory of the OCR engine read_with loaded. Its readings are kept.",
        ),
        definition::<FlagLines>(
            "flag_lines",
            Kind::Change,
            "Flag lines for the user, each with a note: what to look at, such as a reading you \
             couldn't settle. A flag shows on its line in Koharu's window, where the user clears \
             it, and in read_chapter's 'flagged'. Every flag is checked before any is raised, and \
             one bad flag (an unknown ID, an empty note, a flag the line has already) refuses the \
             whole call, with each refused flag and why. Each flag is its own undo step. At most \
             200 flags a call: look over a page's lines first, then flag them in one call. \
             Answers with each flagged line as read_chapter shows it.",
        ),
        definition::<AnswerFlag>(
            "answer_flag",
            Kind::Change,
            "Answer a check's flag on a line 'Not a problem', as the user does in Koharu's              window, when the check is wrong about this line: a glossary name left out of a              first-person line on purpose, say. The flag goes, and the check raises it again              once the line's Japanese or English changes. An overflow flag goes when the English              fits instead, and a note flag_lines raised is the user's to clear. One undo step.",
        ),
    ]
}

fn definition<T: JsonSchema>(name: &'static str, kind: Kind, description: &str) -> Definition {
    Definition {
        name,
        group: Group::Checks,
        kind,
        description: description.to_owned(),
        schema: serde_json::to_value(schema_for!(T)).expect("schema serializes"),
    }
}

#[derive(Deserialize, JsonSchema)]
struct NoArguments {}

#[derive(Deserialize, JsonSchema)]
struct FindSuspectLines {
    /// Page IDs to check; empty or left out for every page.
    #[serde(default)]
    pages: Vec<String>,
    /// Include the lines the user reviewed.
    #[serde(default)]
    reviewed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct FindOrderGuesses {
    /// Page IDs to check; empty or left out for every page.
    #[serde(default)]
    pages: Vec<String>,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Engine {
    MangaOcr,
    PaddleocrVl,
    Baberu,
    Hayai,
    #[serde(rename = "hayai_v2_7")]
    HayaiV2_7,
    MangaOcrAr,
}

impl From<Engine> for OcrModel {
    fn from(engine: Engine) -> Self {
        match engine {
            Engine::MangaOcr => Self::MangaOcr,
            Engine::PaddleocrVl => Self::PaddleOcrVl1_6,
            Engine::Baberu => Self::BaberuOcr,
            Engine::Hayai => Self::HayaiOcr,
            Engine::HayaiV2_7 => Self::HayaiOcrV2_7,
            Engine::MangaOcrAr => Self::MangaOcrAr,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct ReadWith {
    engine: Engine,
    /// Text block IDs to read.
    #[serde(default)]
    elements: Vec<String>,
    /// Page IDs whose every line to read, instead of elements.
    #[serde(default)]
    pages: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SettleReadings {
    /// Text block IDs whose Japanese you checked and kept.
    elements: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
struct FlagLines {
    flags: Vec<FlagLine>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FlagLine {
    /// The line's ID (its element ID).
    element: String,
    /// What the user should look at, in a sentence.
    note: String,
}

#[derive(Deserialize, JsonSchema)]
struct AnswerFlag {
    /// The line's ID (its element ID).
    element: String,
    /// The check whose flag is wrong, as read_chapter's 'flagged' names it.
    check: AnsweredCheck,
}

/// The checks whose flags [`Check::answerable`] says can be answered, as the schema shows them.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum AnsweredCheck {
    Stale,
    Draft,
    Empty,
    Japanese,
    Glossary,
    Ellipsis,
}

impl From<AnsweredCheck> for Check {
    fn from(check: AnsweredCheck) -> Self {
        match check {
            AnsweredCheck::Stale => Self::Stale,
            AnsweredCheck::Draft => Self::Draft,
            AnsweredCheck::Empty => Self::Empty,
            AnsweredCheck::Japanese => Self::Japanese,
            AnsweredCheck::Glossary => Self::Glossary,
            AnsweredCheck::Ellipsis => Self::Ellipsis,
        }
    }
}

pub(super) async fn call(
    handle: &AppHandle<CefRuntime>,
    name: &str,
    arguments: JsonObject,
    control: &koharu_agent::Control,
    cause: &Cause,
) -> Result<Outcome> {
    let invocation = match name {
        "find_suspect_lines" => {
            let FindSuspectLines { pages, reviewed } = parse(arguments)?;
            let pages = ids(&pages)?;
            let snapshot = snapshot(handle).await?;
            let read = agent::read(&snapshot, &[])?;
            let second = handle.state::<SecondReading>();
            let readings = second.readings(&snapshot);
            let loaded = second.loaded().await;
            // The usual character size is the whole chapter's, whatever pages are asked for.
            let suspects = suspect::find(&read, &readings, reviewed)
                .into_iter()
                .filter(|line| pages.is_empty() || pages.contains(&line.page))
                .collect::<Vec<_>>();
            Invocation::read(json!({
                "revision": snapshot.revision(),
                "count": suspects.len(),
                "lines": suspects,
                "engine_loaded": loaded.as_ref().map(second_reading::name),
            }))?
        }
        "find_order_guesses" => {
            let FindOrderGuesses { pages } = parse(arguments)?;
            let snapshot = snapshot(handle).await?;
            let pages = order::guesses(&snapshot, &ids(&pages)?)?;
            Invocation::read(json!({
                "revision": snapshot.revision(),
                "count": pages.len(),
                "pages": pages,
            }))?
        }
        "read_with" => {
            let ReadWith {
                engine,
                elements,
                pages,
            } = parse(arguments)?;
            read_with(handle, engine.into(), &elements, &pages, control).await?
        }
        "settle_readings" => {
            let SettleReadings { elements } = parse(arguments)?;
            let snapshot = snapshot(handle).await?;
            let settled = handle
                .state::<SecondReading>()
                .settle(&snapshot, &ids(&elements)?);
            Invocation::read(json!({
                "settled": settled,
                "no_reading": elements.len() - settled.len(),
            }))?
        }
        "unload_engine" => {
            let unloaded = handle.state::<SecondReading>().unload().await;
            Invocation::read(json!({
                "unloaded": unloaded.as_ref().map(second_reading::name),
            }))?
        }
        "flag_lines" => {
            let FlagLines { flags } = parse(arguments)?;
            flag_lines(handle, flags, cause).await?
        }
        "answer_flag" => {
            let AnswerFlag { element, check } = parse(arguments)?;
            answer_flag(handle, entity(&element)?, check.into(), cause).await?
        }
        _ => bail!("Koharu has no tool {name}"),
    };
    Ok(invocation.into())
}

fn ids(values: &[String]) -> Result<Vec<EntityId>> {
    values.iter().map(|value| entity(value)).collect()
}

async fn snapshot(handle: &AppHandle<CefRuntime>) -> Result<koharu_scene::Snapshot> {
    let current = handle.state::<CurrentProject>();
    let current = current.project.lock().await;
    Ok(current.as_ref().context("no chapter is open")?.snapshot())
}

async fn read_with(
    handle: &AppHandle<CefRuntime>,
    engine: OcrModel,
    elements: &[String],
    pages: &[String],
    control: &koharu_agent::Control,
) -> Result<Invocation> {
    if !handle.state::<Processing>().stops.lock().is_empty() {
        bail!(
            "a process is running in Koharu: wait for it, so the two engines don't share the GPU"
        );
    }
    let snapshot = snapshot(handle).await?;
    let read = agent::read(&snapshot, &ids(pages)?)?;
    let layers = match (elements.is_empty(), pages.is_empty()) {
        (false, true) => ids(elements)?,
        (true, false) => read
            .iter()
            .flat_map(|page| page.lines.iter().map(|line| line.id))
            .collect(),
        (true, true) => bail!("give the elements or pages to read"),
        (false, false) => bail!("give elements or pages, not both"),
    };
    if layers.len() > MOST_LINES {
        bail!(
            "that's {} lines: read at most {MOST_LINES} a call",
            layers.len()
        );
    }
    // The engine that read the lines, not the one Settings picks now: a chapter read before the
    // default changed keeps its engine's Japanese.
    let name = second_reading::name(&engine);
    for layer in &layers {
        if second_reading::read_by(&snapshot, *layer)?.as_deref() == Some(name) {
            bail!("{name} is the OCR engine that read these lines: pick another");
        }
    }
    let readings = handle
        .state::<SecondReading>()
        .read(&snapshot, engine.clone(), &layers, || {
            control.is_cancelled()
        })
        .await?;
    let stopped = readings.len() < layers.len();
    let whole = agent::read(&snapshot, &[])?;
    let lines = readings
        .into_iter()
        .filter_map(|(layer, reading)| {
            whole.iter().find_map(|page| {
                let line = page.lines.iter().find(|line| line.id == layer)?;
                Some(json!({
                    "page_label": page.label,
                    "number": line.number,
                    "id": layer,
                    "japanese": line.japanese,
                    "reading": reading,
                    "agrees": suspect::agrees(&reading, &line.japanese),
                }))
            })
        })
        .collect::<Vec<_>>();
    Invocation::read(json!({
        "engine": second_reading::name(&engine),
        "stopped": stopped,
        "lines": lines,
    }))
}

/// Raises the agent's flags: every flag is checked first, on the chapter as the ones before
/// it leave it, then each is raised as its own undo step, all in the call's one run, with the flag
/// itself as the commit's detail.
async fn flag_lines(
    handle: &AppHandle<CefRuntime>,
    flags: Vec<FlagLine>,
    cause: &Cause,
) -> Result<Invocation> {
    ensure!(!flags.is_empty(), "give the lines to flag");
    ensure!(
        flags.len() <= MOST_LINES,
        "that's {} flags: raise at most {MOST_LINES} a call",
        flags.len()
    );
    let flags = flags
        .into_iter()
        .map(|flag| Ok((entity(&flag.element)?, flag.note)))
        .collect::<Result<Vec<_>>>()?;
    let (commit, page, info) = {
        let current = handle.state::<CurrentProject>();
        let mut current = current.project.lock().await;
        let project = current.as_mut().context("no chapter is open")?;
        let mut preview = project.snapshot();
        let mut refused = Vec::new();
        for (layer, note) in &flags {
            match flags::raise(&preview, *layer, Check::Agent, note) {
                Ok(patch) => preview = preview.preview([&patch])?,
                Err(error) => refused.push(format!("{layer}: {error:#}")),
            }
        }
        ensure!(
            refused.is_empty(),
            "nothing was flagged: {} of the {} flags refused: {}",
            refused.len(),
            flags.len(),
            refused.join("; ")
        );
        let mut last = None;
        for (layer, note) in &flags {
            let cause = cause
                .clone()
                .with_detail(Some(json!({ "element": layer, "note": note }).to_string()));
            let patch = flags::raise(&project.snapshot(), *layer, Check::Agent, note)?;
            last = Some(project.session.commit(patch, &cause, Step::Own).await?);
        }
        (
            last.context("no line to flag")?,
            project.active_page(),
            project.info(),
        )
    };
    let desktop = handle.state::<Desktop>();
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    handle
        .state::<CanvasChannel>()
        .channel
        .publish(desktop.canvas_state());
    let mut layers = flags.iter().map(|(layer, _)| *layer).collect::<Vec<_>>();
    layers.dedup();
    Invocation::changed(json!({
        "revision": commit.revision,
        "project": info,
        "result": { "lines": read_lines(&commit.snapshot, &layers)? },
    }))
}

async fn answer_flag(
    handle: &AppHandle<CefRuntime>,
    layer: EntityId,
    check: Check,
    cause: &Cause,
) -> Result<Invocation> {
    let (commit, page, info) = {
        let current = handle.state::<CurrentProject>();
        let mut current = current.project.lock().await;
        let project = current.as_mut().context("no chapter is open")?;
        let Some(patch) = flags::answer(&project.snapshot(), layer, check)? else {
            bail!("the line has no {} flag", check.name());
        };
        let commit = project.session.commit(patch, cause, Step::Own).await?;
        (commit, project.active_page(), project.info())
    };
    let desktop = handle.state::<Desktop>();
    desktop.synchronize(&commit.snapshot, page, &commit).await?;
    handle
        .state::<CanvasChannel>()
        .channel
        .publish(desktop.canvas_state());
    let content = commit.snapshot.text_layer(layer)?.content()?.id();
    Invocation::changed(json!({
        "revision": commit.revision,
        "project": info,
        "result": {
            "element": layer,
            "flagged": flags::read(&commit.snapshot, content)?,
        },
    }))
}
