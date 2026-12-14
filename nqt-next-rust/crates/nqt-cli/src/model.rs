use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use nqt_local::Embedder;
use nqt_local::model::{InferenceRuntime, PinnedEmbedder, verify_runtime_assets};

use crate::paths::project_dirs;

pub enum Assets {
    Local(PathBuf),
    Cache { offline: bool },
}

impl Assets {
    fn provision(&self, runtime: InferenceRuntime) -> Result<PathBuf> {
        match self {
            // PinnedEmbedder verifies each asset before use.
            Self::Local(path) => Ok(path.clone()),
            Self::Cache { offline } => cached_assets(*offline, runtime),
        }
    }
}

pub struct LazyEmbedder {
    assets: Assets,
    workers: usize,
    runtime: InferenceRuntime,
    inner: Option<Result<PinnedEmbedder, String>>,
}

impl LazyEmbedder {
    pub fn new(assets: Assets, workers: usize, runtime: InferenceRuntime) -> Self {
        Self {
            assets,
            workers,
            runtime,
            inner: None,
        }
    }

    fn inner(&mut self) -> Result<&mut PinnedEmbedder, String> {
        self.inner
            .get_or_insert_with(|| {
                self.assets
                    .provision(self.runtime)
                    .map(|path| PinnedEmbedder::with_runtime(path, self.workers, self.runtime))
                    .map_err(|error| format!("{error:#}"))
            })
            .as_mut()
            .map_err(|error| error.clone())
    }
}

impl Embedder for LazyEmbedder {
    fn fits_passage(&mut self, input: &str) -> Result<bool, String> {
        self.inner()?.fits_passage(input)
    }

    fn embed_passages(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        self.inner()?.embed_passages(inputs)
    }

    fn embed_query(&mut self, input: &str) -> Result<Vec<f32>, String> {
        self.inner()?.embed_query(input)
    }

    fn model_initializations(&self) -> u64 {
        self.inner
            .as_ref()
            .and_then(|model| model.as_ref().ok())
            .map_or(0, Embedder::model_initializations)
    }

    fn model_initialization_ms(&self) -> u64 {
        self.inner
            .as_ref()
            .and_then(|model| model.as_ref().ok())
            .map_or(0, Embedder::model_initialization_ms)
    }

    fn inference_device(&self) -> Option<&'static str> {
        self.inner.as_ref()?.as_ref().ok()?.inference_device()
    }
}

fn verify(path: &Path, runtime: InferenceRuntime) -> Result<()> {
    verify_runtime_assets(path, runtime)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("could not verify model assets in {}", path.display()))
}

fn cached_assets(offline: bool, runtime: InferenceRuntime) -> Result<PathBuf> {
    let (model, revision) = runtime.model_source();
    let cache = project_dirs()?.cache_dir().join("models").join(model);
    let target = cache.join(runtime.index_config().revision);
    match fs::symlink_metadata(&target) {
        Ok(_) => {
            // Verified at publish time and again when each asset is loaded.
            return Ok(target);
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error)
                .with_context(|| format!("could not access model cache {}", target.display()));
        }
    }
    if offline {
        bail!(
            "pinned model {model} at revision {revision} ({}) is not cached; supply --model-dir or omit --offline to download it",
            runtime.label()
        );
    }

    fs::create_dir_all(&cache)?;
    let stage = tempfile::Builder::new()
        .prefix("download-")
        .tempdir_in(&cache)?;
    download_assets(stage.path(), runtime)?;
    verify(stage.path(), runtime)?;

    // Another process may have published the same verified revision while we downloaded.
    if let Err(error) = fs::rename(stage.path(), &target) {
        verify(&target, runtime).with_context(|| {
            format!(
                "could not publish verified model assets to {}: {error}",
                target.display()
            )
        })?;
    }
    Ok(target)
}

fn download_assets(stage: &Path, runtime: InferenceRuntime) -> Result<()> {
    let (model, revision) = runtime.model_source();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(900)))
        .build()
        .into();
    for &(filename, _) in runtime.assets() {
        let url = format!("https://huggingface.co/{model}/resolve/{revision}/{filename}");
        let mut response = agent.get(&url).call().with_context(|| {
            format!("could not download pinned model asset {filename} from {url}")
        })?;
        let path = stage.join(filename);
        fs::create_dir_all(path.parent().expect("model asset has a parent"))?;
        let mut file = File::create_new(path)?;
        io::copy(&mut response.body_mut().as_reader(), &mut file)
            .with_context(|| format!("could not save downloaded model asset {filename}"))?;
    }
    Ok(())
}
