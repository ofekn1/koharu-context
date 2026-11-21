//! The Read tool (the fork's own): a block for a line Detect
//! missed, read by OCR and cleaned as Detect's own lines are, as one undo step. The block, its bubble
//! link, its place in the reading order and its mask are `cfmt::add_block`'s; this runs them on the
//! open project with the pipeline's OCR and Inpaint. The MCP server calls
//! [`add_block`] as its own `add_block` tool, adding no logic of its own.

use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail};
use cfmt::add_block::{self as block, Added, Author, Clean, Cleaning, PageBox, Plan, Refusal};
use koharu_desktop::Desktop;
use koharu_pipeline::{
    Bounds, Committer, InpaintingMask, Operation, Pipeline, Request, RunStatus, Scope, Stage,
    StageOutput, StopToken,
};
use koharu_scene::{Cause, Commit, EntityId, Revision, RunId, Snapshot, Step};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, Manager as _, State};
use tauri_runtime_cef::CefRuntime;

use super::{
    ChannelExt as _, Error,
    canvas::CanvasChannel,
    processing::{Job, JobChannel, JobId, JobState, Processing},
    project::CurrentProject,
};

/// What the Read tool's box became.
#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "outcome", content = "value", rename_all = "snake_case")]
pub enum ReadBox {
    Added(Added),
    /// The box's center was on this block, which the Read tool selects instead.
    Existing(EntityId),
}

/// The Read tool: a block for the Japanese in `area` on the open page, added as the user's.
#[tauri::command]
#[specta::specta]
pub(crate) async fn read_box(
    area: PageBox,
    handle: AppHandle<CefRuntime>,
    project: State<'_, CurrentProject>,
) -> std::result::Result<ReadBox, Error> {
    let page = project
        .project
        .lock()
        .await
        .as_ref()
        .context("no project is open")?
        .active_page()
        .context("the project has no active page")?;
    let cause = Cause::user("Read").in_run(RunId::new());
    match add_block(&handle, page, area, Clean::Auto, Author::User, &cause).await {
        Ok(added) => Ok(ReadBox::Added(added)),
        Err(error) => match error.downcast_ref::<Refusal>() {
            Some(Refusal::OnBlock { layer }) => Ok(ReadBox::Existing(*layer)),
            _ => Err(error.into()),
        },
    }
}

/// Adds a block for the Japanese in `area` on `page`: Detect's kind of block, in its place in the
/// reading order, read by OCR alone and cleaned as `clean` says, as one undo step. A refusal is a
/// [`Refusal`] error, and adds nothing. Once the block is added, a later failure leaves it in place,
/// and the error names it.
pub(crate) async fn add_block(
    handle: &AppHandle<CefRuntime>,
    page: EntityId,
    area: PageBox,
    clean: Clean,
    author: Author,
    cause: &Cause,
) -> Result<Added> {
    // The job slot is held from before the block's commit to the end, so no other job runs between
    // the block and its OCR.
    let (plan, layer, step, mut job, commit) = {
        let project = handle.state::<CurrentProject>();
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let snapshot = project.snapshot();
        let plan = block::plan(&snapshot, page, area, clean)?;
        let job = JobSlot::claim(handle, page)?;
        let (patch, layer) = block::add(&snapshot, &plan, &author)?;
        let commit = project.session.commit(patch, cause, Step::Own).await?;
        (plan, layer, commit.revision, job, commit)
    };
    show(handle, &commit).await?;

    // OCR reads the block before it's linked to a bubble: scoped to a block in a bubble, it would
    // read the bubble's other lines too.
    job.stage(Stage::Ocr);
    let read = run(
        handle,
        &job,
        step,
        cause,
        Operation::Only { stage: Stage::Ocr },
        Scope::Entities(vec![layer]),
        None,
    )
    .await;

    let (snapshot, linked) = {
        let project = handle.state::<CurrentProject>();
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let mut commits = Vec::new();
        let link = block::link(&project.snapshot(), &plan, layer, &author)
            .with_context(|| format!("block {layer} was added, but not linked to its bubble"))?;
        if let Some(patch) = link {
            commits.push(
                project
                    .session
                    .commit(patch, cause, Step::Join(step))
                    .await?,
            );
        }
        if let Some(patch) = block::mask(&project.snapshot(), &plan).await? {
            commits.push(
                project
                    .session
                    .commit(patch, cause, Step::Join(step))
                    .await?,
            );
        }
        (project.snapshot(), commits.pop())
    };
    if let Some(commit) = linked {
        show(handle, &commit).await?;
    }
    if let Err(error) = read {
        job.fail(&error);
        bail!("block {layer} was added, but OCR didn't read it: {error:#}");
    }

    if plan.cleaning == Cleaning::Now {
        job.stage(Stage::Inpainting);
        if let Err(error) = clean_now(handle, &job, step, cause, &plan).await {
            job.fail(&error);
            bail!("block {layer} was added and read, but cleaning it failed: {error:#}");
        }
    }

    let content = snapshot.text_layer(layer)?.content()?;
    Ok(Added {
        layer,
        after: block::previous(&snapshot, page, layer)?,
        in_bubble: plan.bubble.is_some(),
        japanese: content
            .source()?
            .map(|source| source.text.value)
            .unwrap_or_default(),
        cleaning: plan.cleaning,
    })
}

/// A block's new box, for its caller to check.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Reboxed {
    pub layer: EntityId,
    /// The box as it was set, cut to the page: x, y, width, height.
    pub r#box: [f64; 4],
    pub in_bubble: bool,
    pub cleaning: Cleaning,
    /// The block's Japanese, which is still what was read in the old box.
    pub japanese: String,
}

/// Gives a block Detect found a new box: the box every read shows, OCR reads and, outside
/// a bubble, the English is lettered in. What the box now covers is cleaned as `clean` says, as a
/// new block's is, in one undo step. The Japanese is left as it is, for the caller to read again:
/// the pipeline's OCR scoped to a block in a bubble reads the bubble's other lines too, and can't
/// replace Japanese a person or an agent wrote.
pub(crate) async fn rebox(
    handle: &AppHandle<CefRuntime>,
    layer: EntityId,
    area: PageBox,
    clean: Clean,
    cause: &Cause,
) -> Result<Reboxed> {
    let (plan, step, mut job, commit) = {
        let project = handle.state::<CurrentProject>();
        let mut project = project.project.lock().await;
        let project = project.as_mut().context("no project is open")?;
        let snapshot = project.snapshot();
        let (plan, region) = block::replan(&snapshot, layer, area, clean)?;
        let job = JobSlot::claim(handle, plan.page)?;
        let patch = block::rebox(&snapshot, region, &plan)?;
        let commit = project.session.commit(patch, cause, Step::Own).await?;
        let step = commit.revision;
        let mut commit = commit;
        if let Some(patch) = block::mask(&project.snapshot(), &plan).await? {
            commit = project
                .session
                .commit(patch, cause, Step::Join(step))
                .await?;
        }
        // The line checks: a block outside a bubble is lettered in its box, so the overflow check
        // lays its page out again.
        let commit = super::chapter::after_edit(project, commit, &[layer], cause).await;
        (plan, step, job, commit)
    };
    show(handle, &commit).await?;
    if plan.cleaning == Cleaning::Now {
        job.stage(Stage::Inpainting);
        if let Err(error) = clean_now(handle, &job, step, cause, &plan).await {
            job.fail(&error);
            bail!("block {layer} has its new box, but cleaning it failed: {error:#}");
        }
    }
    let area = plan.area;
    Ok(Reboxed {
        layer,
        r#box: [area.x, area.y, area.width, area.height],
        in_bubble: plan.bubble.is_some(),
        cleaning: plan.cleaning,
        japanese: commit
            .snapshot
            .text_layer(layer)?
            .content()?
            .source()?
            .map(|source| source.text.value)
            .unwrap_or_default(),
    })
}

/// Cleans the plan's mask now, as the brush's Remove does: Inpaint on the box alone, over the page's
/// cleanup.
async fn clean_now(
    handle: &AppHandle<CefRuntime>,
    job: &JobSlot,
    step: Revision,
    cause: &Cause,
    plan: &Plan,
) -> Result<()> {
    let mask = plan.mask.as_ref().context("nothing to clean")?;
    let area = plan.area;
    run(
        handle,
        job,
        step,
        cause,
        Operation::Only {
            stage: Stage::Inpainting,
        },
        Scope::Region {
            page: plan.page,
            bounds: Bounds {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height,
            },
        },
        Some(InpaintingMask {
            page: plan.page,
            png: Arc::from(block::png(mask)?),
        }),
    )
    .await
}

/// Runs a pipeline stage as `processing::process` does, but waits for it, and joins its commits to
/// the block's undo step.
async fn run(
    handle: &AppHandle<CefRuntime>,
    job: &JobSlot,
    step: Revision,
    cause: &Cause,
    operation: Operation,
    scope: Scope,
    inpainting_mask: Option<InpaintingMask>,
) -> Result<()> {
    let snapshot = handle
        .state::<CurrentProject>()
        .project
        .lock()
        .await
        .as_ref()
        .context("no project is open")?
        .snapshot();
    let pipeline = handle.state::<Pipeline>().inner().clone();
    let request = Request {
        operation,
        scope,
        stop: job.stop.clone(),
        progress: None,
        inpainting_mask,
    };
    let mut committer = JoinedCommitter {
        handle: handle.clone(),
        step,
        cause: cause.clone(),
    };
    let report = pipeline
        .execute(snapshot, request, &mut committer)
        .await
        .map_err(|error| anyhow!("{error:#}"))?;
    if report.status == RunStatus::Stopped {
        bail!("it was stopped");
    }
    Ok(())
}

/// As `processing::process`'s committer, with each commit joined to the block's undo step.
struct JoinedCommitter {
    handle: AppHandle<CefRuntime>,
    step: Revision,
    cause: Cause,
}

#[async_trait::async_trait]
impl Committer for JoinedCommitter {
    async fn commit(&mut self, output: StageOutput) -> Result<Snapshot> {
        let commit = {
            let project = self.handle.state::<CurrentProject>();
            let mut project = project.project.lock().await;
            let project = project.as_mut().context("no project is open")?;
            let Some(commit) = project
                .commit_rebased(output.patch, &self.cause, Step::Join(self.step))
                .await?
            else {
                return Ok(project.snapshot());
            };
            commit
        };
        show(&self.handle, &commit).await?;
        Ok(commit.snapshot)
    }
}

/// Brings the canvas up to `commit`, as upstream's edits do.
async fn show(handle: &AppHandle<CefRuntime>, commit: &Commit) -> Result<()> {
    let page = handle
        .state::<CurrentProject>()
        .project
        .lock()
        .await
        .as_ref()
        .and_then(|project| project.active_page());
    let desktop = handle.state::<Desktop>();
    desktop.synchronize(&commit.snapshot, page, commit).await?;
    handle
        .state::<CanvasChannel>()
        .channel
        .publish(desktop.canvas_state());
    Ok(())
}

/// The pipeline's one job slot, which `processing::process` refuses to start beside, held as a job
/// of its own: the activity list shows it with its Stop, and the screens refresh when it ends.
struct JobSlot {
    handle: AppHandle<CefRuntime>,
    job: Job,
    stop: StopToken,
}

impl JobSlot {
    fn claim(handle: &AppHandle<CefRuntime>, page: EntityId) -> Result<Self> {
        let processing = handle.state::<Processing>();
        let id = JobId::new();
        let stop = StopToken::default();
        {
            let mut stops = processing.stops.lock();
            if !stops.is_empty() {
                return Err(Refusal::JobRunning.into());
            }
            stops.insert(id, stop.clone());
        }
        let job = Job {
            id,
            state: JobState::Running,
            completed: 0,
            total: 0,
            page: Some(page),
            stage: None,
            model: None,
            error: None,
        };
        processing.jobs.lock().insert(id, job.clone());
        Ok(Self {
            handle: handle.clone(),
            job,
            stop,
        })
    }

    fn stage(&mut self, stage: Stage) {
        self.job.stage = Some(stage);
        self.publish();
    }

    fn fail(&mut self, error: &anyhow::Error) {
        self.job.state = if self.stop.stopped() {
            JobState::Stopped
        } else {
            JobState::Failed
        };
        self.job.error = Some(format!("{error:#}"));
    }

    fn publish(&self) {
        self.handle
            .state::<Processing>()
            .jobs
            .lock()
            .insert(self.job.id, self.job.clone());
        self.handle
            .state::<JobChannel>()
            .channel
            .publish(self.job.clone());
    }
}

impl Drop for JobSlot {
    fn drop(&mut self) {
        if self.job.state == JobState::Running {
            self.job.state = JobState::Finished;
        }
        let processing = self.handle.state::<Processing>();
        processing.stops.lock().remove(&self.job.id);
        processing.jobs.lock().remove(&self.job.id);
        self.handle
            .state::<JobChannel>()
            .channel
            .publish(self.job.clone());
    }
}
