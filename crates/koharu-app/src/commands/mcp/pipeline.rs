//! The Pipeline group: `run_pipeline`, run as the window's Run runs it (`processing::process`), so
//! the run is a job in the window: its progress bar shows it, its Stop stops it, and Run waits for
//! it. It holds the one job slot, sends MCP progress when the harness asks, and stops when the
//! harness cancels the call or the server stops. Each committed page is its own undo step, as with
//! Run. Upstream's Agent tab tool is replaced rather than called, since it publishes no job.
//! When upstream changes `process`, check this against it.
//!
//! `read_page_text` runs Detection and OCR the same way, as a job, but on a copy of the pages' art in
//! a chapter held in memory, so the open chapter and its history never see the blocks.
//!
//! `unload` is the window's Unload beside Run (`chapter::unload_models`), so an agent can free the
//! GPU between Koharu's stages and a model on this PC.

use std::{collections::HashSet, sync::Arc};

use anyhow::{Context as _, Result, anyhow, bail};
use koharu_agent::{Control, Invocation};
use koharu_desktop::Desktop;
use koharu_pipeline::{
    Committer, Operation, Progress, Report, RunStatus, Scope, Stage, StageOutput, StopToken,
};
use koharu_scene::{AssetInput, AssetRole, At, EntityId, PageDraft, Session, Snapshot};
use parking_lot::Mutex;
use rmcp::{
    RoleServer,
    model::{JsonObject, ProgressNotificationParam},
    service::RequestContext,
};
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Manager as _};
use tauri_runtime_cef::CefRuntime;

use super::{
    Definition, Group, Kind, Outcome,
    editing::{entity, parse},
};
use crate::commands::{
    ChannelExt as _,
    canvas::CanvasChannel,
    chapter,
    processing::{Job, JobChannel, JobId, JobState, Processing},
    project::CurrentProject,
    second_reading::SecondReading,
};

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Step {
    Full,
    Detection,
    Ocr,
    Translation,
    Inpainting,
}

#[derive(Deserialize, JsonSchema)]
struct RunPipeline {
    operation: Step,
    /// Page IDs; with pages and elements both empty, the whole chapter.
    #[serde(default)]
    pages: Vec<String>,
    /// Text block IDs, instead of pages.
    #[serde(default)]
    elements: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ReadPageText {
    /// Page IDs of the open chapter to read.
    pages: Vec<String>,
}

/// The most pages `read_page_text` reads a call, so one call stays one tool result.
const MOST_PAGES: usize = 10;

#[derive(Deserialize, JsonSchema)]
struct NoArguments {}

pub(super) fn definitions() -> Vec<Definition> {
    vec![
        Definition {
            name: "run_pipeline",
            group: Group::Pipeline,
            kind: Kind::Change,
            description: "Run Koharu's pipeline (full, or one stage: detection, ocr, translation, \
                      inpainting) on the open chapter: the whole chapter, some pages, or some text \
                      blocks. It shows in Koharu's progress bar, where the user can stop it, and \
                      reports progress. Each page it changes is its own undo step."
                .to_owned(),
            schema: serde_json::to_value(schema_for!(RunPipeline)).expect("schema serializes"),
        },
        Definition {
            name: "read_page_text",
            group: Group::Pipeline,
            kind: Kind::Read,
            description: format!(
                "Read pages' Japanese with Detection and OCR without keeping anything: the \
                 blocks Detection would find on each page's art and OCR's reading of each, in \
                 reading order, with read_chapter's number, type and box. Runs on a copy of the \
                 pages' art, so the open chapter, its blocks and its history stay as they are, \
                 whether or not the pages have blocks already. For reading a chapter's text you \
                 aren't going to translate, such as to match terms with an older translation; \
                 to translate a page, use run_pipeline. It shows in Koharu's progress bar, where \
                 the user can stop it, and loads Detection's and OCR's models (call unload when \
                 done). At most {MOST_PAGES} pages a call, each given once. A stopped call \
                 answers with only the pages OCR got through, and lists the others' IDs as \
                 'unread'."
            ),
            schema: serde_json::to_value(schema_for!(ReadPageText)).expect("schema serializes"),
        },
        Definition {
            name: "unload",
            group: Group::Pipeline,
            kind: Kind::Frees,
            description: "Free the GPU of every model Koharu loaded, as Unload beside Run does: \
                          Detection's, OCR's and Inpainting's, read_with's engine, and the \
                          translate model beside Run (in LM Studio or Ollama too). Call it when \
                          done with run_pipeline or read_with, before a model on this PC needs \
                          the GPU. The next run loads what it needs again. Changes no chapter; \
                          answers with what it unloaded, and with server_error when LM Studio or \
                          Ollama couldn't unload the translate model (Koharu's own are freed \
                          anyway)."
                .to_owned(),
            schema: serde_json::to_value(schema_for!(NoArguments)).expect("schema serializes"),
        },
    ]
}

pub(super) async fn call(
    handle: &AppHandle<CefRuntime>,
    name: &str,
    arguments: JsonObject,
    control: &Control,
    context: &RequestContext<RoleServer>,
    cause: &koharu_scene::Cause,
) -> Result<Outcome> {
    match name {
        "run_pipeline" => run_pipeline(handle, arguments, control, context, cause).await,
        "read_page_text" => read_page_text(handle, arguments, control, context, cause).await,
        "unload" => {
            let _: NoArguments = parse(arguments)?;
            let unloaded = chapter::unload_models(
                &handle.state::<koharu_pipeline::Pipeline>(),
                &handle.state::<SecondReading>(),
            )
            .await;
            Ok(Invocation::read(json!({ "unloaded": unloaded }))?.into())
        }
        _ => bail!("Koharu has no tool {name}"),
    }
}

async fn run_pipeline(
    handle: &AppHandle<CefRuntime>,
    arguments: JsonObject,
    control: &Control,
    context: &RequestContext<RoleServer>,
    cause: &koharu_scene::Cause,
) -> Result<Outcome> {
    let arguments: RunPipeline = parse(arguments)?;
    let scope = match (arguments.pages.is_empty(), arguments.elements.is_empty()) {
        (true, true) => Scope::Project,
        (false, true) => Scope::Pages(ids(&arguments.pages)?),
        (true, false) => Scope::Entities(ids(&arguments.elements)?),
        (false, false) => bail!("give pages or elements, not both"),
    };
    let operation = match arguments.operation {
        Step::Full => Operation::Full,
        Step::Detection => only(Stage::Detection),
        Step::Ocr => only(Stage::Ocr),
        Step::Translation => only(Stage::Translation),
        Step::Inpainting => only(Stage::Inpainting),
    };
    let snapshot = handle
        .state::<CurrentProject>()
        .project
        .lock()
        .await
        .as_ref()
        .context("no chapter is open")?
        .snapshot();
    let mut slot = JobSlot::claim(handle, control)?;
    let mut committer = WindowCommitter {
        handle: handle.clone(),
        cause: cause.clone(),
    };
    let report = run_as_job(
        handle,
        &mut slot,
        context,
        snapshot,
        operation,
        scope,
        &mut committer,
        |page| page,
        |_| {},
    )
    .await?;
    let stopped = report.status == RunStatus::Stopped;
    Ok(Outcome {
        invocation: Invocation::changed(json!({
            "stopped": stopped,
            "base_revision": report.base,
            "final_revision": report.final_revision,
            "completed": report.completed,
            "total": report.total,
            "elapsed_ms": report.elapsed.as_millis(),
        }))?,
        stopped,
    })
}

/// The one job slot, held by a run in the window as Run's are. Dropping it frees the slot and
/// publishes the job's end however the call ends: the harness cancelling an MCP call drops its
/// future in the middle of the run, so the cleanup can't wait for the run to return.
struct JobSlot {
    handle: AppHandle<CefRuntime>,
    id: JobId,
    stop: StopToken,
    /// Stops the run when the harness cancels the call.
    watcher: tauri::async_runtime::JoinHandle<()>,
    /// How the job ends; a slot dropped before the run says otherwise ends `Stopped`.
    state: JobState,
    error: Option<String>,
}

impl JobSlot {
    /// Takes the slot, failing while another job holds it, and shows the job in the progress bar.
    fn claim(handle: &AppHandle<CefRuntime>, control: &Control) -> Result<Self> {
        let id = JobId::new();
        let stop = StopToken::default();
        {
            let processing = handle.state::<Processing>();
            let mut stops = processing.stops.lock();
            if !stops.is_empty() {
                bail!("another process is already running in Koharu: wait for it, or ask the user");
            }
            stops.insert(id, stop.clone());
        }
        let job = Job {
            id,
            state: JobState::Running,
            completed: 0,
            total: 0,
            page: None,
            stage: None,
            model: None,
            error: None,
        };
        handle
            .state::<Processing>()
            .jobs
            .lock()
            .insert(id, job.clone());
        handle.state::<JobChannel>().channel.publish(job);
        let watcher = tauri::async_runtime::spawn({
            let control = control.clone();
            let stop = stop.clone();
            async move {
                control.cancelled().await;
                stop.stop();
            }
        });
        Ok(Self {
            handle: handle.clone(),
            id,
            stop,
            watcher,
            state: JobState::Stopped,
            error: None,
        })
    }
}

impl Drop for JobSlot {
    fn drop(&mut self) {
        self.watcher.abort();
        let processing = self.handle.state::<Processing>();
        processing.stops.lock().remove(&self.id);
        let job = processing.jobs.lock().remove(&self.id).map(|mut job| {
            job.state = self.state;
            job.error = self.error.take();
            job
        });
        if let Some(job) = job {
            self.handle.state::<JobChannel>().channel.publish(job);
        }
    }
}

/// Runs `operation` on `snapshot` as `slot`'s job: it shows in the progress bar with `shown`
/// naming each page the run is on, stops on the user's Stop or the harness cancelling, sends MCP
/// progress when asked, and passes each progress event to `seen`.
#[allow(clippy::too_many_arguments)]
async fn run_as_job(
    handle: &AppHandle<CefRuntime>,
    slot: &mut JobSlot,
    context: &RequestContext<RoleServer>,
    snapshot: Snapshot,
    operation: Operation,
    scope: Scope,
    committer: &mut dyn Committer,
    shown: impl Fn(EntityId) -> EntityId + Send + Sync + 'static,
    seen: impl Fn(&Progress) + Send + Sync + 'static,
) -> Result<Report> {
    let request = koharu_pipeline::Request {
        operation,
        scope,
        stop: slot.stop.clone(),
        progress: Some(progress(handle.clone(), slot.id, context, shown, seen)),
        inpainting_mask: None,
    };
    let pipeline = handle.state::<koharu_pipeline::Pipeline>().inner().clone();
    let result = pipeline.execute(snapshot, request, committer).await;
    (slot.state, slot.error) = match &result {
        Ok(report) if report.status == RunStatus::Stopped => (JobState::Stopped, None),
        Ok(_) => (JobState::Finished, None),
        Err(error) => (JobState::Failed, Some(format!("{error:#}"))),
    };
    result.map_err(|error| anyhow!(error))
}

async fn read_page_text(
    handle: &AppHandle<CefRuntime>,
    arguments: JsonObject,
    control: &Control,
    context: &RequestContext<RoleServer>,
    cause: &koharu_scene::Cause,
) -> Result<Outcome> {
    let arguments: ReadPageText = parse(arguments)?;
    let pages = page_ids(&arguments.pages)?;
    let open = handle
        .state::<CurrentProject>()
        .project
        .lock()
        .await
        .as_ref()
        .context("no chapter is open")?
        .snapshot();
    // Before any art is copied, so a call while another job runs fails at once.
    let mut slot = JobSlot::claim(handle, control)?;

    // A chapter in memory holding only the pages' art, under the same labels and sizes, so the
    // stages read the page as they would in the chapter and nothing reaches the chapter's files.
    let source = AssetRole::new("source")?;
    let mut art = Vec::with_capacity(pages.len());
    for page in &pages {
        let value = open.page(*page)?.page()?;
        let asset = open
            .asset(*page, &source)?
            .with_context(|| format!("page {page} has no source image"))?;
        let bytes = open.read_blob(asset.blob).await?;
        art.push((*page, value, asset, bytes));
    }
    let mut copy = Session::memory().await?;
    let mut copied = Vec::with_capacity(art.len());
    let patch = copy.snapshot().patch(|edit| {
        for (page, value, asset, bytes) in art {
            let id = edit.add_page(
                PageDraft::new(value.label, value.width, value.height),
                At::End,
            )?;
            edit.set_asset(
                id,
                &source,
                AssetInput::new(bytes.to_vec(), asset.media_type, asset.metadata),
            )?;
            copied.push((id, page));
        }
        Ok(())
    })?;
    copy.commit(patch, cause, koharu_scene::Step::Own).await?;

    let shown = copied.clone();
    let snapshot = copy.snapshot();
    let mut committer = MemoryCommitter {
        session: copy,
        cause: cause.clone(),
    };
    // The copied pages OCR got through. A stopped run leaves the rest half done, which would read
    // as pages with no text.
    let read_through = Arc::new(Mutex::new(HashSet::new()));
    let report = run_as_job(
        handle,
        &mut slot,
        context,
        snapshot,
        Operation::Through { stage: Stage::Ocr },
        Scope::Project,
        &mut committer,
        move |page| {
            shown
                .iter()
                .find(|(copy, _)| *copy == page)
                .map_or(page, |(_, open)| *open)
        },
        {
            let read_through = read_through.clone();
            move |event| {
                if let Some(page) = ocr_done(event) {
                    read_through.lock().insert(page);
                }
            }
        },
    )
    .await?;
    drop(slot);
    let stopped = report.status == RunStatus::Stopped;
    let read_through = read_through.lock().clone();
    let unread = copied
        .iter()
        .filter(|(copy, _)| !read_through.contains(copy))
        .map(|(_, open)| *open)
        .collect::<Vec<_>>();

    let read = cfmt::agent::read(&committer.session.snapshot(), &[])?
        .into_iter()
        .filter(|page| read_through.contains(&page.page))
        .map(|page| {
            let id = copied
                .iter()
                .find(|(copy, _)| *copy == page.page)
                .map_or(page.page, |(_, open)| *open);
            let lines = page
                .lines
                .into_iter()
                .map(|line| {
                    json!({
                        "number": line.number,
                        "type": line.kind,
                        "japanese": line.japanese,
                        "box": line.r#box,
                    })
                })
                .collect::<Vec<_>>();
            json!({ "page": id, "label": page.label, "lines": lines })
        })
        .collect::<Vec<_>>();
    let mut answer = json!({ "stopped": stopped, "pages": read });
    if !unread.is_empty() {
        answer["unread"] = json!(unread);
    }
    Ok(Outcome {
        invocation: Invocation::read(answer)?,
        stopped,
    })
}

fn only(stage: Stage) -> Operation {
    Operation::Only { stage }
}

fn ids(values: &[String]) -> Result<Vec<koharu_scene::EntityId>> {
    values.iter().map(|value| entity(value)).collect()
}

/// `read_page_text`'s pages: at least one, at most `MOST_PAGES`, each once.
fn page_ids(values: &[String]) -> Result<Vec<EntityId>> {
    if values.is_empty() {
        bail!("give at least one page");
    }
    if values.len() > MOST_PAGES {
        bail!("at most {MOST_PAGES} pages a call");
    }
    let pages = ids(values)?;
    for (index, page) in pages.iter().enumerate() {
        if pages[..index].contains(page) {
            bail!("page {page} is given twice");
        }
    }
    Ok(pages)
}

/// The page OCR got through, when `event` says so: it ran, or it had nothing to read there. The
/// pipeline sends these only once a stage's output is kept, so a stopped page never counts.
fn ocr_done(event: &Progress) -> Option<EntityId> {
    match event {
        Progress::Finished {
            page,
            stage: Stage::Ocr,
            ..
        }
        | Progress::Skipped {
            page,
            stage: Stage::Ocr,
        } => Some(*page),
        _ => None,
    }
}

/// The run's progress: the window's job, as `process` updates it, and MCP progress when the
/// harness gave a token. The sink is called from the pipeline's threads; one task sends the MCP
/// notifications in order.
fn progress(
    handle: AppHandle<CefRuntime>,
    id: JobId,
    context: &RequestContext<RoleServer>,
    shown: impl Fn(EntityId) -> EntityId + Send + Sync + 'static,
    seen: impl Fn(&Progress) + Send + Sync + 'static,
) -> koharu_pipeline::ProgressSink {
    let notify = context.meta.get_progress_token().map(|token| {
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<(f64, f64, String)>();
        let peer = context.peer.clone();
        tauri::async_runtime::spawn(async move {
            while let Some((done, total, message)) = receiver.recv().await {
                let mut param =
                    ProgressNotificationParam::new(token.clone(), done).with_message(message);
                if total > 0.0 {
                    param = param.with_total(total);
                }
                if peer.notify_progress(param).await.is_err() {
                    break;
                }
            }
        });
        sender
    });
    let counts = Arc::new(Mutex::new((0_usize, 0_usize)));
    Arc::new(move |event: Progress| {
        seen(&event);
        let (update, message) = {
            let mut counts = counts.lock();
            match event {
                Progress::Started { pages, stages } => {
                    *counts = (0, pages.len().saturating_mul(stages.len()));
                    (
                        Some((None, None, None)),
                        format!("{} pages, {} stages", pages.len(), stages.len()),
                    )
                }
                Progress::Loading { page, stage, model } => (
                    Some((Some(page), Some(stage), Some(model.clone()))),
                    format!("loading {model} for {stage}"),
                ),
                Progress::Running { stage, .. } => (None, format!("{stage}")),
                Progress::Finished {
                    page, stage, model, ..
                } => {
                    counts.0 = counts.0.saturating_add(1).min(counts.1);
                    (
                        Some((Some(page), Some(stage), Some(model))),
                        format!("{stage} done"),
                    )
                }
                Progress::Skipped { page, stage } => {
                    counts.0 = counts.0.saturating_add(1).min(counts.1);
                    (
                        Some((Some(page), Some(stage), None)),
                        format!("{stage} skipped"),
                    )
                }
            }
        };
        let (completed, total) = *counts.lock();
        if let Some((page, stage, model)) = update {
            let job = handle
                .state::<Processing>()
                .jobs
                .lock()
                .get_mut(&id)
                .map(|job| {
                    job.completed = completed;
                    job.total = total;
                    job.page = page.map(&shown);
                    job.stage = stage;
                    job.model = model;
                    job.clone()
                });
            if let Some(job) = job {
                handle.state::<JobChannel>().channel.publish(job);
            }
        }
        if let Some(sender) = &notify {
            let _ = sender.send((completed as f64, total as f64, message));
        }
    })
}

/// Keeps each stage output in a chapter held in memory, which goes when the call ends.
struct MemoryCommitter {
    session: Session,
    cause: koharu_scene::Cause,
}

#[async_trait::async_trait]
impl Committer for MemoryCommitter {
    async fn commit(&mut self, output: StageOutput) -> Result<Snapshot> {
        let patch = output.patch.rebase_on(&self.session.snapshot())?;
        if patch.is_empty() {
            return Ok(self.session.snapshot());
        }
        Ok(self
            .session
            .commit(patch, &self.cause, koharu_scene::Step::Own)
            .await?
            .snapshot)
    }
}

/// Commits each stage output as Run's committer does: one undo step each, shown on the canvas.
struct WindowCommitter {
    handle: AppHandle<CefRuntime>,
    cause: koharu_scene::Cause,
}

#[async_trait::async_trait]
impl Committer for WindowCommitter {
    async fn commit(&mut self, output: StageOutput) -> Result<Snapshot> {
        let (commit, page) = {
            let current = self.handle.state::<CurrentProject>();
            let mut current = current.project.lock().await;
            let project = current.as_mut().context("no chapter is open")?;
            let Some(commit) = project
                .commit_rebased(output.patch, &self.cause, koharu_scene::Step::Own)
                .await?
            else {
                return Ok(project.snapshot());
            };
            (commit, project.active_page())
        };
        let snapshot = commit.snapshot.clone();
        let desktop = self.handle.state::<Desktop>();
        desktop.synchronize(&commit.snapshot, page, &commit).await?;
        self.handle
            .state::<CanvasChannel>()
            .channel
            .publish(desktop.canvas_state());
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use koharu_pipeline::{Progress, Stage};
    use koharu_scene::EntityId;

    use super::{MOST_PAGES, ocr_done, page_ids};

    fn id() -> String {
        serde_json::to_value(EntityId::new())
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn page_ids_takes_one_to_most_pages_each_once() {
        assert!(page_ids(&[]).is_err());
        let most = (0..MOST_PAGES).map(|_| id()).collect::<Vec<_>>();
        assert_eq!(page_ids(&most).unwrap().len(), MOST_PAGES);
        let too_many = (0..=MOST_PAGES).map(|_| id()).collect::<Vec<_>>();
        assert!(page_ids(&too_many).is_err());
        let page = id();
        assert!(page_ids(&[page.clone(), id(), page]).is_err());
        assert!(page_ids(&["not an id".to_owned()]).is_err());
    }

    #[test]
    fn only_ocr_finishing_or_skipping_a_page_counts() {
        let page = EntityId::new();
        let finished = |stage| Progress::Finished {
            page,
            stage,
            model: "model".to_owned(),
            elapsed: std::time::Duration::ZERO,
        };
        assert_eq!(ocr_done(&finished(Stage::Ocr)), Some(page));
        assert_eq!(
            ocr_done(&Progress::Skipped {
                page,
                stage: Stage::Ocr
            }),
            Some(page)
        );
        assert_eq!(ocr_done(&finished(Stage::Detection)), None);
        assert_eq!(
            ocr_done(&Progress::Running {
                page,
                stage: Stage::Ocr,
                model: "model".to_owned(),
            }),
            None
        );
    }
}
