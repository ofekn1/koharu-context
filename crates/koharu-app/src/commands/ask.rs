//! The Ask tab's commands: an ask's lines as Koharu holds them, the chapter's asks, the
//! estimate and the call, writing a version and taking it back, and previewing one on the page.
//! The chat itself is `cfmt::ask`'s; writing goes through Write's own path, as one undo step.

use anyhow::{Context as _, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cfmt::{
    ask::{self, Ask, AskEstimate, AskSummary, AskedLine, Asks, Prepared, Setup, VersionLine},
    llm::{Budget, LocalServer, ModelInfo, OpenRouter, ReadsImages},
    send::{SendModel, Source},
    writeback::{self, WriteLine},
};
use koharu_desktop::Desktop;
use koharu_rasterizer::RasterOptions;
use koharu_scene::EntityId;
use koharu_translator::Translator;
use serde::Serialize;
use specta::Type;
use tauri::State;

use super::{
    Error,
    canvas::CanvasChannel,
    chapter::{
        OpenChapter, SENDING, SendSettings, WriteDone, hosted, local_server, open_chapter,
        openrouter_key, prices, send_source, take_send_slot, write_run,
    },
    project::CurrentProject,
};

fn prepared(open: &OpenChapter, setup: &Setup) -> Result<Prepared> {
    ask::prepare(
        &open.series,
        &open.chapter,
        &open.blocks,
        SendSettings::load()?.whos_who,
        setup,
    )
}

fn asks(open: &OpenChapter) -> Asks {
    Asks::new(&open.dir)
}

/// An ask's lines as Koharu holds them now, and what goes out with them.
#[derive(Clone, Debug, Serialize, Type)]
pub struct AskLines {
    /// In reading order.
    pub lines: Vec<AskedLine>,
    /// The sent lines just before and after them, for *Add the line before* and *after*.
    pub before: Option<EntityId>,
    pub after: Option<EntityId>,
    /// The characters and terms it sends, by ID in the series' order: those that come up in its
    /// lines, and the pinned ones.
    pub glossary: Vec<String>,
}

/// `setup`'s lines of the open chapter as Koharu holds them now. Free.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_ask_lines(
    setup: Setup,
    project: State<'_, CurrentProject>,
) -> std::result::Result<AskLines, Error> {
    let open = open_chapter(&project).await?;
    let prepared = prepared(&open, &setup)?;
    Ok(AskLines {
        lines: prepared.lines,
        before: prepared.before,
        after: prepared.after,
        glossary: prepared.glossary,
    })
}

/// The open chapter's asks, newest first, for Earlier asks.
#[tauri::command]
#[specta::specta]
pub(crate) async fn list_asks(
    project: State<'_, CurrentProject>,
) -> std::result::Result<Vec<AskSummary>, Error> {
    let open = open_chapter(&project).await?;
    Ok(asks(&open)
        .of_chapter(&open.chapter)?
        .iter()
        .map(|ask| ask.summary(&open.blocks))
        .collect())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn open_ask(
    id: String,
    project: State<'_, CurrentProject>,
) -> std::result::Result<Ask, Error> {
    let open = open_chapter(&project).await?;
    Ok(asks(&open).load(&open.chapter, &id)?)
}

/// The ask `id` with `setup`, or a new one with it while `id` is None.
fn ask_with(open: &OpenChapter, id: Option<&str>, setup: Setup) -> Result<Ask> {
    let asks = asks(open);
    Ok(match id {
        Some(id) => {
            let mut ask = asks.load(&open.chapter, id)?;
            ask.set_setup(setup);
            ask
        }
        None => asks.new_ask(&open.series.series, &open.chapter, setup)?,
    })
}

/// Whether `model` reads images, for Ask's page switch: as the server on this PC says, or as
/// OpenRouter's public list has it, which the hosted APIs' models are listed in too. An unpriced
/// hosted model isn't in that list, so its provider's own model list says. Free.
async fn reads_images(model: &SendModel, info: &ModelInfo) -> Result<ReadsImages> {
    Ok(if model.source.local() {
        local_server(model.source).await?.reads_images(&model.model).await
    } else if info.unpriced.is_some() {
        let listed = Translator::models()
            .await?
            .models
            .into_iter()
            .find(|listed| {
                send_source(listed.provider) == Some(model.source)
                    && listed.model.as_deref() == Some(model.model.as_str())
            });
        match listed {
            Some(listed) if listed.vision => ReadsImages::YES,
            Some(_) => ReadsImages::no("Its provider's model list says it reads only text."),
            None => ReadsImages::no(
                "Neither OpenRouter's list nor its provider's has this model, so it isn't known whether it reads images.",
            ),
        }
    } else {
        info.reads_images()
    })
}

/// Whether `model` reads images, and why not: Ask's page switch is greyed out with the reason for
/// one that doesn't. Free.
#[tauri::command]
#[specta::specta]
pub(crate) async fn send_model_reads_images(
    model: SendModel,
) -> std::result::Result<ReadsImages, Error> {
    Ok(reads_images(&model, &prices(&model).await?).await?)
}

/// What asking `question` of the ask `id` (a new one while None) with `setup`, on `model`,
/// should cost before a repair, with the page's share when it goes. Free: it calls no model.
#[tauri::command]
#[specta::specta]
pub(crate) async fn estimate_ask(
    model: SendModel,
    setup: Setup,
    id: Option<String>,
    question: String,
    project: State<'_, CurrentProject>,
) -> std::result::Result<AskEstimate, Error> {
    let open = open_chapter(&project).await?;
    let prepared = prepared(&open, &setup)?;
    let pages = setup.page_image;
    let ask = ask_with(&open, id.as_deref(), setup)?;
    let info = prices(&model).await?;
    let pages = pages && reads_images(&model, &info).await?.reads;
    Ok(prepared.estimate(
        &ask.turns,
        question.trim(),
        &info,
        &model,
        &open.runs,
        pages,
    )?)
}

/// Asks `model` `question` about the ask `id` (a new one while None) with `setup`: the paid call on
/// OpenRouter and a hosted API's key, under `cap_usd`; free on this PC. Its Stop is Send's. The ask
/// is
/// saved with the question and the reply, and returned.
#[tauri::command]
#[specta::specta]
pub(crate) async fn ask(
    cap_usd: f64,
    model: SendModel,
    setup: Setup,
    id: Option<String>,
    question: String,
    project: State<'_, CurrentProject>,
) -> std::result::Result<Ask, Error> {
    let control = take_send_slot(cap_usd)?;
    let result = async {
        let open = open_chapter(&project).await?;
        let mut prepared = prepared(&open, &setup)?;
        let pages = setup.page_image;
        let mut ask = ask_with(&open, id.as_deref(), setup)?;
        let runs = &open.runs;
        // With the switch on, a model that reads no images gets the ask without the page.
        macro_rules! reply {
            ($client:expr, $info:expr, $reads:expr) => {{
                if pages && $reads.reads {
                    let images = ask::page_images(&open.snapshot, prepared.pages()).await?;
                    prepared.attach_pages(images);
                }
                ask::reply(
                    $client, $info, &model, cap_usd, runs, &prepared, &mut ask, &question, &control,
                )
                .await
            }};
        }
        match model.source {
            Source::OpenRouter => {
                let mut client = OpenRouter::new(openrouter_key()?, Budget::new(cap_usd))?;
                client.check_key()?;
                let info = client.model_info(&model.model).await?;
                reply!(&mut client, &info, info.reads_images())?;
            }
            source if !source.local() => {
                let mut client = hosted(source, Budget::new(cap_usd))?;
                let info = client.model_info(&model.id()).await;
                let reads = reads_images(&model, &info).await?;
                reply!(&mut client, &info, reads)?;
            }
            source => {
                let mut client = local_server(source).await?;
                let info = LocalServer::model_info(&model.id());
                let reads = client.reads_images(&model.model).await;
                reply!(&mut client, &info, reads)?;
            }
        }
        asks(&open).save(&ask)?;
        Ok::<_, anyhow::Error>(ask)
    }
    .await;
    *SENDING.lock() = None;
    Ok(result?)
}

/// What using a version did.
#[derive(Clone, Debug, Serialize, Type)]
pub struct UsedVersion {
    pub ask: Ask,
    pub done: WriteDone,
}

/// Writes `english`, the reply at `reply`'s version `version` as the user used it (edited or not),
/// over whatever its lines hold, as Write writes a run: one undo step, the lines checked again.
/// The ask records the write, with its revision for Undo.
#[tauri::command]
#[specta::specta]
pub(crate) async fn use_version(
    id: String,
    reply: u32,
    version: u32,
    english: Vec<VersionLine>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<UsedVersion, Error> {
    let open = open_chapter(&project).await?;
    let asks = asks(&open);
    let mut ask = asks.load(&open.chapter, &id)?;
    let (reply, version) = (reply as usize, version as usize);
    let run = ask::give_run(&open.runs, &ask, reply, &english, &open.blocks)?;
    let layers = english.iter().map(|line| line.layer).collect::<Vec<_>>();
    let done = write_run(&run, &layers, &desktop, &project, &canvas_channel).await?;
    ask.wrote(reply, version, english, done.revision)?;
    asks.save(&ask)?;
    Ok(UsedVersion { ask, done })
}

/// Marks the ask's write at `turn` as undone, once History's *Undo just this* took it back.
#[tauri::command]
#[specta::specta]
pub(crate) async fn set_ask_undone(
    id: String,
    turn: u32,
    project: State<'_, CurrentProject>,
) -> std::result::Result<Ask, Error> {
    let open = open_chapter(&project).await?;
    let asks = asks(&open);
    let mut ask = asks.load(&open.chapter, &id)?;
    ask.undone(turn as usize)?;
    asks.save(&ask)?;
    Ok(ask)
}

/// A piece of the open page as it would look with a version written: the box around a line's
/// lettering, in page pixels, and its pixels.
#[derive(Clone, Debug, Serialize, Type)]
pub struct PreviewPiece {
    pub layer: EntityId,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// A WebP image, as a data URL.
    pub image: String,
}

/// How far a piece reaches past the line's box and lettering, as a share of the box: lettering
/// that spills out of its box still covers what it replaces.
const PREVIEW_MARGIN: f32 = 0.08;

/// The open page with `english` written over the lines it covers there, as the native renderer
/// letters it, cut to each of those lines: the window lays the pieces over the canvas while a
/// version card is pointed at. Nothing is written. `run` is the reply's, which the lines would be
/// written from.
#[tauri::command]
#[specta::specta]
pub(crate) async fn preview_version(
    run: String,
    english: Vec<VersionLine>,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
) -> std::result::Result<Vec<PreviewPiece>, Error> {
    Ok(preview(&run, english, &desktop, &project).await?)
}

async fn preview(
    run: &str,
    english: Vec<VersionLine>,
    desktop: &Desktop,
    project: &CurrentProject,
) -> Result<Vec<PreviewPiece>> {
    let (snapshot, page) = {
        let project = project.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        (project.snapshot(), project.active_page())
    };
    let Some(page) = page else {
        return Ok(Vec::new());
    };
    let open = open_chapter(project).await?;
    // The run as Use would give it this English, in memory only.
    let (variant, run_id) = cfmt::runs::split_ref(run)?;
    let mut translation = open
        .runs
        .load(variant, run_id, &open.series.series, &open.chapter)?;
    for block in &mut translation.blocks {
        block.translation = english.iter().find_map(|line| {
            let content = open.blocks.iter().find(|b| b.layer == line.layer)?.content;
            (content.to_string() == block.id).then(|| line.english.trim().to_owned())
        });
    }
    let plan = writeback::plan(&open.blocks, run, &translation);
    let lines = plan
        .write
        .iter()
        .chain(&plan.typed)
        .chain(&plan.agent)
        .chain(&plan.stale)
        .collect::<Vec<&WriteLine>>();
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let release = writeback::release(&snapshot, &lines)?;
    let previewed = if release.is_empty() {
        snapshot
    } else {
        snapshot.preview([&release])?
    };
    let write = writeback::write(&previewed, &lines, run)?;
    let previewed = previewed.preview([&write])?;

    let frame = desktop.renderer().render(&previewed, page).await?;
    let rasterizer = desktop.rasterizer().await?;
    let raster_frame = frame.raster_frame()?;
    let raster =
        tokio_rayon::spawn(move || rasterizer.rasterize(&raster_frame, RasterOptions::default()))
            .await?;
    let mut pieces = Vec::new();
    // Only the open page's lines are in its frame: a version's lines on another page have no piece.
    for line in &english {
        let Some(layer) = frame.layer(line.layer) else {
            continue;
        };
        let bounds = layer.bounds();
        let mut edges = [
            bounds.x,
            bounds.y,
            bounds.x + bounds.width,
            bounds.y + bounds.height,
        ];
        if let Some(element) = layer.element_frame() {
            let (cx, cy) = (
                element.x + element.width / 2.0,
                element.y + element.height / 2.0,
            );
            let (sin, cos) = element.angle_degrees.to_radians().sin_cos();
            let half_w = (element.width * cos.abs() + element.height * sin.abs()) / 2.0;
            let half_h = (element.width * sin.abs() + element.height * cos.abs()) / 2.0;
            let margin = PREVIEW_MARGIN * element.width.max(element.height);
            edges = [
                edges[0].min(cx - half_w - margin),
                edges[1].min(cy - half_h - margin),
                edges[2].max(cx + half_w + margin),
                edges[3].max(cy + half_h + margin),
            ];
        }
        let image = &raster.image;
        let clamp = |value: f32, origin: i32, size: u32| {
            (value.round() as i64 - i64::from(origin)).clamp(0, i64::from(size)) as u32
        };
        let left = clamp(edges[0], raster.left, image.width());
        let top = clamp(edges[1], raster.top, image.height());
        let right = clamp(edges[2], raster.left, image.width());
        let bottom = clamp(edges[3], raster.top, image.height());
        if right <= left || bottom <= top {
            continue;
        }
        let piece =
            image::imageops::crop_imm(image, left, top, right - left, bottom - top).to_image();
        let webp = webp::Encoder::from_rgba(piece.as_raw(), piece.width(), piece.height())
            .encode(90.0)
            .to_vec();
        pieces.push(PreviewPiece {
            layer: line.layer,
            x: f64::from(left as i32 + raster.left),
            y: f64::from(top as i32 + raster.top),
            width: f64::from(right - left),
            height: f64::from(bottom - top),
            image: format!("data:image/webp;base64,{}", STANDARD.encode(webp)),
        });
    }
    Ok(pieces)
}
