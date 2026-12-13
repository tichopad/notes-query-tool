use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use nqt_local::Embedder;
use nqt_local::model::{ASSETS, CandleEmbedder, MODEL_ID, MODEL_REVISION, verify_assets};

use crate::paths::project_dirs;

pub enum Assets {
    Local(PathBuf),
    Cache { offline: bool },
}

impl Assets {
    fn provision(&self) -> Result<PathBuf> {
        match self {
            // CandleEmbedder verifies every asset before use; don't hash 470 MB twice.
            Self::Local(path) => Ok(path.clone()),
            Self::Cache { offline } => cached_assets(*offline),
        }
    }
}

pub struct LazyEmbedder {
    assets: Assets,
    workers: usize,
    inner: Option<Result<CandleEmbedder, String>>,
}

impl LazyEmbedder {
    pub fn new(assets: Assets, workers: usize) -> Self {
        Self {
            assets,
            workers,
            inner: None,
        }
    }

    fn inner(&mut self) -> Result<&mut CandleEmbedder, String> {
        self.inner
            .get_or_insert_with(|| {
                self.assets
                    .provision()
                    .map(|path| CandleEmbedder::new(path, self.workers))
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
}

fn verify(path: &Path) -> Result<()> {
    verify_assets(path)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("could not verify model assets in {}", path.display()))
}

fn cached_assets(offline: bool) -> Result<PathBuf> {
    let cache = project_dirs()?.cache_dir().join("models").join(MODEL_ID);
    let target = cache.join(MODEL_REVISION);
    match fs::symlink_metadata(&target) {
        Ok(_) => {
            // Verified at publish time; CandleEmbedder re-verifies each asset on load.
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
            "pinned model {MODEL_ID} at revision {MODEL_REVISION} is not cached; supply --model-dir or omit --offline to download it"
        );
    }

    fs::create_dir_all(&cache)?;
    let stage = tempfile::Builder::new()
        .prefix("download-")
        .tempdir_in(&cache)?;
    download_assets(stage.path())?;
    verify(stage.path())?;

    // Another process may have published the same verified revision while we downloaded.
    if let Err(error) = fs::rename(stage.path(), &target) {
        verify(&target).with_context(|| {
            format!(
                "could not publish verified model assets to {}: {error}",
                target.display()
            )
        })?;
    }
    Ok(target)
}

fn download_assets(stage: &Path) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(900)))
        .build()
        .into();
    for &(filename, _) in ASSETS {
        let url = format!("https://huggingface.co/{MODEL_ID}/resolve/{MODEL_REVISION}/{filename}");
        let mut response = agent.get(&url).call().with_context(|| {
            format!("could not download pinned model asset {filename} from {url}")
        })?;
        let mut file = File::create_new(stage.join(filename))?;
        io::copy(&mut response.body_mut().as_reader(), &mut file)
            .with_context(|| format!("could not save downloaded model asset {filename}"))?;
    }
    Ok(())
}
