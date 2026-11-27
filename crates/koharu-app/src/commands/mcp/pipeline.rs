//! The Pipeline group: `run_pipeline`, run as the window's Run runs it (`processing::process`), so
//! the run is a job in the window: its progress bar shows it, its Stop stops it, and Run waits for
//! it. It holds the one job slot, sends MCP progress when the harness asks, and stops when the
//! harness cancels the call or the server stops. Each committed page is its own undo step, as with
//! Run. Upstream's Agent tab tool is replaced rather than called, since it publishes no job.
//! When upstream changes `process`, check this against it.
//!
//! `unload` is the window's Unload beside Run (`chapter::unload_models`), so an agent can free the
//! GPU between Koharu's stages and a model on this PC.

use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail};
use koharu_agent::{Control, Invocation};
use koharu_desktop::Desktop;
use koharu_pipeline::{
    Committer, Operation, Progress, RunStatus, Scope, Stage, StageOutput, StopToken,
};
use koharu_scene::Snapshot;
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
    let request = koharu_pipeline::Request {
        operation,
        scope,
        stop,
        progress: Some(progress(handle.clone(), id, context)),
        inpainting_mask: None,
    };
    let pipeline = handle.state::<koharu_pipeline::Pipeline>().inner().clone();
    let mut committer = WindowCommitter {
        handle: handle.clone(),
        cause: cause.clone(),
    };
    let result = pipeline.execute(snapshot, request, &mut committer).await;
    watcher.abort();

    let (state, error) = match &result {
        Ok(report) if report.status == RunStatus::Stopped => (JobState::Stopped, None),
        Ok(_) => (JobState::Finished, None),
        Err(error) => (JobState::Failed, Some(format!("{error:#}"))),
    };
    let processing = handle.state::<Processing>();
    processing.stops.lock().remove(&id);
    let job = processing.jobs.lock().remove(&id).map(|mut job| {
        job.state = state;
        job.error = error;
        job
    });
    if let Some(job) = job {
        handle.state::<JobChannel>().channel.publish(job);
    }

    let report = result.map_err(|error| anyhow!(error))?;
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

fn only(stage: Stage) -> Operation {
    Operation::Only { stage }
}

fn ids(values: &[String]) -> Result<Vec<koharu_scene::EntityId>> {
    values.iter().map(|value| entity(value)).collect()
}

/// The run's progress: the window's job, as `process` updates it, and MCP progress when the
/// harness gave a token. The sink is called from the pipeline's threads; one task sends the MCP
/// notifications in order.
fn progress(
    handle: AppHandle<CefRuntime>,
    id: JobId,
    context: &RequestContext<RoleServer>,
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
                    job.page = page;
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
