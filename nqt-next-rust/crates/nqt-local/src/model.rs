use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Instant;

use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use nqt_core::IndexConfig;
use rayon::{ThreadPool, ThreadPoolBuilder};
use sha2::{Digest, Sha256};
use tokenizers::{Encoding, PaddingDirection, Tokenizer, TruncationParams};

use crate::Embedder;

#[cfg(feature = "onnx")]
mod onnx;
mod streaming;

pub const MODEL_ID: &str = "intfloat/multilingual-e5-small";
pub const MODEL_REVISION: &str = "614241f622f53c4eeff9890bdc4f31cfecc418b3";

const TOKENIZER: (&str, &str) = (
    "tokenizer.json",
    "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39",
);
const CONFIG: (&str, &str) = (
    "config.json",
    "69137736cab8b8903a07fe8afaafdda25aac55415a12a55d1bffa9f581abf959",
);
const WEIGHTS: (&str, &str) = (
    "model.safetensors",
    "1a55775f53449dac10a2bcbc312469fac40b96d53198c407081a831f81c98477",
);
pub const ASSETS: &[(&str, &str)] = &[TOKENIZER, CONFIG, WEIGHTS];
#[cfg(feature = "onnx")]
const ONNX: (&str, &str) = (
    "onnx/model.onnx",
    "ca456c06b3a9505ddfd9131408916dd79290368331e7d76bb621f1cba6bc8665",
);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InferenceRuntime {
    #[default]
    Candle,
    CandleStreaming,
    #[cfg(feature = "onnx")]
    OnnxCpu,
    #[cfg(feature = "onnx-gpu")]
    OnnxAuto,
}

impl InferenceRuntime {
    pub fn label(self) -> &'static str {
        match self {
            Self::Candle => "candle",
            Self::CandleStreaming => "candle-streaming",
            #[cfg(feature = "onnx")]
            Self::OnnxCpu => "onnx-cpu",
            #[cfg(feature = "onnx-gpu")]
            Self::OnnxAuto => "onnx-auto",
        }
    }

    pub fn assets(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Candle | Self::CandleStreaming => ASSETS,
            #[cfg(feature = "onnx")]
            _ => &[TOKENIZER, ONNX],
        }
    }

    pub fn index_config(self) -> IndexConfig {
        match self {
            Self::Candle | Self::CandleStreaming => reference_config(),
            #[cfg(feature = "onnx")]
            _ => IndexConfig {
                // Same upstream revision, different serialized graph and kernels.
                revision: format!("{MODEL_REVISION}+onnx.{}", ONNX.1),
                ..reference_config()
            },
        }
    }

    #[cfg(feature = "onnx")]
    fn prefers_gpu(self) -> bool {
        #[cfg(feature = "onnx-gpu")]
        {
            self == Self::OnnxAuto
        }
        #[cfg(not(feature = "onnx-gpu"))]
        {
            false
        }
    }
}

impl FromStr for InferenceRuntime {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        match value {
            "candle" => Ok(Self::Candle),
            "candle-streaming" => Ok(Self::CandleStreaming),
            #[cfg(feature = "onnx")]
            "onnx-cpu" => Ok(Self::OnnxCpu),
            #[cfg(not(feature = "onnx"))]
            "onnx-cpu" => Err("onnx-cpu requires the onnx Cargo feature".into()),
            #[cfg(feature = "onnx-gpu")]
            "onnx-auto" => Ok(Self::OnnxAuto),
            #[cfg(not(feature = "onnx-gpu"))]
            "onnx-auto" => Err("onnx-auto requires the onnx-gpu Cargo feature".into()),
            _ => Err("expected candle, candle-streaming, onnx-cpu or onnx-auto".into()),
        }
    }
}

const DIMENSIONS: usize = 384;
pub const MAX_TOKENS: usize = 512;
const BATCH_SIZE: usize = 4;
const PASSAGE_PREFIX: &str = "passage: ";
const QUERY_PREFIX: &str = "query: ";

pub fn reference_config() -> IndexConfig {
    IndexConfig {
        model: MODEL_ID.into(),
        revision: MODEL_REVISION.into(),
        tokenizer: TOKENIZER.1.into(),
        preprocessing: 1,
        normalization: 1,
        chunking: 1,
        dimensions: DIMENSIONS,
    }
}

fn check_digest(
    path: &Path,
    digest: impl std::fmt::LowerHex,
    expected: &str,
) -> Result<(), String> {
    if format!("{digest:x}") != expected {
        return Err(format!(
            "model asset {} failed SHA-256 verification",
            path.display()
        ));
    }
    Ok(())
}

pub fn verify_assets(dir: &Path) -> Result<(), String> {
    verify_runtime_assets(dir, InferenceRuntime::Candle)
}

pub fn verify_runtime_assets(dir: &Path, runtime: InferenceRuntime) -> Result<(), String> {
    for (name, expected) in runtime.assets() {
        let path = dir.join(name);
        let mut hash = Sha256::new();
        File::open(&path)
            .and_then(|mut file| io::copy(&mut file, &mut hash))
            .map_err(|error| format!("cannot verify model asset {}: {error}", path.display()))?;
        check_digest(&path, hash.finalize(), expected)?;
    }
    Ok(())
}

fn read_verified(dir: &Path, (name, expected): (&str, &str)) -> Result<Vec<u8>, String> {
    let path = dir.join(name);
    let bytes = fs::read(&path)
        .map_err(|error| format!("cannot read model asset {}: {error}", path.display()))?;
    check_digest(&path, Sha256::digest(&bytes), expected)?;
    Ok(bytes)
}

pub struct E5Embedder {
    assets: PathBuf,
    workers: usize,
    runtime: InferenceRuntime,
    tokenizer: Option<Tokenizer>,
    model: Option<Model>,
    model_initializations: u64,
    model_initialization_ms: u64,
}

pub type CandleEmbedder = E5Embedder;

enum Model {
    Candle {
        model: Box<BertModel>,
        pool: ThreadPool,
    },
    #[cfg(feature = "onnx")]
    Onnx(onnx::OnnxModel),
}

impl E5Embedder {
    pub fn new(assets: PathBuf, workers: usize) -> Self {
        Self::with_runtime(assets, workers, InferenceRuntime::Candle)
    }

    pub fn with_runtime(assets: PathBuf, workers: usize, runtime: InferenceRuntime) -> Self {
        Self {
            assets,
            workers: workers.max(1),
            runtime,
            tokenizer: None,
            model: None,
            model_initializations: 0,
            model_initialization_ms: 0,
        }
    }

    fn tokenizer(&mut self) -> Result<&mut Tokenizer, String> {
        if self.tokenizer.is_none() {
            let bytes = read_verified(&self.assets, TOKENIZER)?;
            let tokenizer = Tokenizer::from_bytes(bytes)
                .map_err(|error| format!("cannot load E5 tokenizer: {error}"))?;
            self.tokenizer = Some(tokenizer);
        }
        Ok(self.tokenizer.as_mut().expect("tokenizer initialized"))
    }

    fn load_model(&self) -> Result<Model, String> {
        match self.runtime {
            InferenceRuntime::Candle | InferenceRuntime::CandleStreaming => {
                let pool = ThreadPoolBuilder::new()
                    .num_threads(self.workers)
                    .build()
                    .map_err(|error| format!("cannot start Candle CPU workers: {error}"))?;
                let config: Config = serde_json::from_slice(&read_verified(&self.assets, CONFIG)?)
                    .map_err(|error| format!("cannot load E5 configuration: {error}"))?;
                let model = if self.runtime == InferenceRuntime::CandleStreaming {
                    let weights = streaming::load(&self.assets)?;
                    BertModel::load(
                        VarBuilder::from_tensors(weights, DType::F32, &Device::Cpu),
                        &config,
                    )
                } else {
                    let weights = read_verified(&self.assets, WEIGHTS)?;
                    VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)
                        .and_then(|weights| BertModel::load(weights, &config))
                }
                .map_err(|error| format!("cannot load E5 weights: {error}"))?;
                Ok(Model::Candle {
                    model: Box::new(model),
                    pool,
                })
            }
            #[cfg(feature = "onnx")]
            _ => {
                let bytes = read_verified(&self.assets, ONNX)?;
                onnx::OnnxModel::load(&bytes, self.workers, self.runtime.prefers_gpu())
                    .map(Model::Onnx)
            }
        }
    }

    fn initialize(&mut self) -> Result<(), String> {
        let started = Instant::now();
        self.model = Some(self.load_model()?);
        self.model_initializations += 1;
        self.model_initialization_ms += started.elapsed().as_millis() as u64;
        Ok(())
    }

    fn infer(&mut self, encodings: &mut [Encoding]) -> Result<Vec<Vec<f32>>, String> {
        if self.model.is_none() {
            self.initialize()?;
        }
        let inputs = Inputs::new(encodings);
        match self.model.as_mut().expect("model initialized") {
            Model::Candle { model, pool } => {
                // Candle's CPU kernels use the active Rayon pool.
                pool.install(|| forward(model, inputs))
                    .map_err(|error| format!("E5 inference failed: {error}"))
            }
            #[cfg(feature = "onnx")]
            Model::Onnx(model) => match model.forward(&inputs) {
                Err(_) if model.uses_gpu() => {
                    self.model = None;
                    self.runtime = InferenceRuntime::OnnxCpu;
                    self.initialize()?;
                    let Some(Model::Onnx(model)) = self.model.as_mut() else {
                        unreachable!("initialized ONNX CPU fallback");
                    };
                    model.forward(&inputs)
                }
                result => result,
            },
        }
    }
}

fn encode(tokenizer: &Tokenizer, prefix: &str, text: &str) -> Result<Encoding, String> {
    tokenizer
        .encode(format!("{prefix}{text}"), true)
        .map_err(|error| format!("E5 tokenization failed: {error}"))
}

struct Inputs {
    shape: (usize, usize),
    ids: Vec<u32>,
    types: Vec<u32>,
    mask: Vec<u32>,
}

impl Inputs {
    fn new(encodings: &mut [Encoding]) -> Self {
        let length = encodings.iter().map(Encoding::len).max().unwrap_or(0);
        for encoding in encodings.iter_mut() {
            // The pinned XLM-R tokenizer uses id 1 for <pad>.
            encoding.pad(length, 1, 0, "<pad>", PaddingDirection::Right);
        }
        let collect =
            |field: fn(&Encoding) -> &[u32]| encodings.iter().flat_map(field).copied().collect();
        Self {
            shape: (encodings.len(), length),
            ids: collect(Encoding::get_ids),
            types: collect(Encoding::get_type_ids),
            mask: collect(Encoding::get_attention_mask),
        }
    }
}

fn forward(model: &BertModel, inputs: Inputs) -> candle_core::Result<Vec<Vec<f32>>> {
    let ids = Tensor::from_vec(inputs.ids, inputs.shape, &Device::Cpu)?;
    let types = Tensor::from_vec(inputs.types, inputs.shape, &Device::Cpu)?;
    let mask = Tensor::from_vec(inputs.mask, inputs.shape, &Device::Cpu)?;
    let hidden = model.forward(&ids, &types, Some(&mask))?;
    pool_hidden(&hidden, &mask)
}

fn pool_hidden(hidden: &Tensor, mask: &Tensor) -> candle_core::Result<Vec<Vec<f32>>> {
    let mask = mask.to_dtype(DType::F32)?;
    let included = hidden.broadcast_mul(&mask.unsqueeze(2)?)?;
    let pooled = included.sum(1)?.broadcast_div(&mask.sum_keepdim(1)?)?;
    let lengths = pooled.sqr()?.sum_keepdim(1)?.sqrt()?;
    pooled.broadcast_div(&lengths)?.to_vec2()
}

impl Embedder for E5Embedder {
    fn fits_passage(&mut self, text: &str) -> Result<bool, String> {
        Ok(encode(self.tokenizer()?, PASSAGE_PREFIX, text)?.len() <= MAX_TOKENS)
    }

    fn embed_passages(&mut self, passages: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let mut embeddings = Vec::with_capacity(passages.len());
        for batch in passages.chunks(BATCH_SIZE) {
            let tokenizer = self.tokenizer()?;
            let mut encodings = Vec::with_capacity(batch.len());
            for passage in batch {
                let encoding = encode(tokenizer, PASSAGE_PREFIX, passage)?;
                if encoding.len() > MAX_TOKENS {
                    return Err(format!("E5 passage exceeds the {MAX_TOKENS}-token budget"));
                }
                encodings.push(encoding);
            }
            embeddings.extend(self.infer(&mut encodings)?);
        }
        Ok(embeddings)
    }

    fn embed_query(&mut self, query: &str) -> Result<Vec<f32>, String> {
        let tokenizer = self.tokenizer()?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(|error| format!("cannot configure E5 query truncation: {error}"))?;
        let encoded = encode(tokenizer, QUERY_PREFIX, query);
        tokenizer
            .with_truncation(None)
            .map_err(|error| format!("cannot reset E5 tokenizer: {error}"))?;
        let mut embeddings = self.infer(&mut [encoded?])?;
        Ok(embeddings.pop().expect("one query embedding"))
    }

    fn model_initializations(&self) -> u64 {
        self.model_initializations
    }

    fn model_initialization_ms(&self) -> u64 {
        self.model_initialization_ms
    }

    fn inference_device(&self) -> Option<&'static str> {
        match self.model.as_ref()? {
            Model::Candle { .. } => Some("cpu"),
            #[cfg(feature = "onnx")]
            Model::Onnx(model) => Some(if model.uses_gpu() { "webgpu" } else { "cpu" }),
        }
    }
}
