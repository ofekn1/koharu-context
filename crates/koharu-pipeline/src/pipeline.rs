use std::sync::Arc;

use anyhow::{Context as _, Result};
use arc_swap::ArcSwap;
use koharu_config::Config;
use koharu_scene::Snapshot;

use crate::{
    Committer, PipelineConfig, PipelineError, Report, Request, ResourceSnapshot,
    execution::Execution, resources::ResourceMonitor, stage_runner::StageRunner,
};

#[derive(Clone)]
pub struct Pipeline {
    current: Arc<ArcSwap<StageRunner>>,
    resources: Arc<ResourceMonitor>,
    execution: Arc<tokio::sync::Mutex<()>>,
    // Fork: the Koharu fork's Load and Unload reach Translate's model through this.
    translator: koharu_translator::Translator,
}

impl Pipeline {
    pub fn load(device: koharu_ml::Device) -> Result<Self> {
        Self::from_config(
            PipelineConfig::load()?,
            koharu_translator::ProvidersConfig::load()?,
            device,
        )
    }

    #[tracing::instrument(skip_all)]
    pub fn from_config(
        config: Config<PipelineConfig>,
        providers: Config<koharu_translator::ProvidersConfig>,
        device: koharu_ml::Device,
    ) -> Result<Self> {
        let translator = koharu_translator::Translator::from_config(device.clone(), providers)?;
        let resources = ResourceMonitor::new(&device);
        let runner = {
            let value = config.read()?;
            StageRunner::new(&value, translator.clone(), &device, resources.clone())?
        };
        let current = Arc::new(ArcSwap::from_pointee(runner));
        let watched = current.clone();
        // Fork: kept for `translator`; the watcher takes its own clone.
        let kept = translator.clone();
        let watched_resources = resources.clone();
        let _watcher = tokio::runtime::Handle::try_current()
            .context("pipeline requires a Tokio runtime")?
            .spawn(async move {
                let mut changes = config.subscribe();
                while changes.changed().await.is_ok() {
                    let runner = config.read().and_then(|value| {
                        StageRunner::new(
                            &value,
                            translator.clone(),
                            &device,
                            watched_resources.clone(),
                        )
                    });
                    match runner {
                        Ok(runner) => watched.store(Arc::new(runner)),
                        Err(error) => tracing::error!(%error, "failed to reload pipeline"),
                    }
                }
            });
        Ok(Self {
            current,
            resources,
            execution: Arc::new(tokio::sync::Mutex::new(())),
            translator: kept,
        })
    }

    pub fn subscribe_resources(&self) -> tokio::sync::watch::Receiver<ResourceSnapshot> {
        self.resources.start();
        self.resources.subscribe()
    }

    // Fork: the Koharu fork's Load and Unload, to free the GPU for a model on this PC.
    // Translate's model is shared by every reload of the stages, so it's loaded and asked about
    // here; `unload_model` doesn't wait, and a busy stage keeps its model, as when upstream
    // unloads one stage for another.
    #[must_use]
    pub fn translator(&self) -> &koharu_translator::Translator {
        &self.translator
    }

    pub fn unload_model(&self, stage: crate::Stage) -> bool {
        self.current.load().stages().unload(stage)
    }

    #[tracing::instrument(skip_all)]
    pub async fn execute(
        &self,
        snapshot: Snapshot,
        request: Request,
        committer: &mut dyn Committer,
    ) -> std::result::Result<Report, PipelineError> {
        let _execution = self.execution.lock().await;
        // Every run, the window's, MCP's and the Agent tab's, keeps the computer awake while it
        // goes on, as upstream's 311e17ac does from its scheduler's run.
        let _awake = koharu_runtime::keep_awake();
        let report = Execution::new(
            self.current.load_full(),
            self.resources.clone(),
            snapshot,
            request,
            committer,
        )?
        .run()
        .await;
        // Fork, after upstream c60ea084: libtorch's cache grows page by page, as pages need
        // different sizes, and the GPU counts it as used until it's emptied. Runs are serialized
        // by `execution`, so this one was the last.
        koharu_ml::torch::Cuda::empty_cache();
        report
    }
}
