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
#[cfg(feature = "onnx")]
const SMALL_INT8: (&str, &str) = (
    "onnx/model_qint8_avx512_vnni.onnx",
    "dd476dd0c2514e9b9be83aeb3853fac0763e0bdf4a71645407587d77c48a2d88",
);
#[cfg(feature = "onnx")]
const BASE_TOKENIZER: (&str, &str) = (
    "tokenizer.json",
    "62c24cdc13d4c9952d63718d6c9fa4c287974249e16b7ade6d5a85e7bbb75626",
);
#[cfg(feature = "onnx")]
const BASE_ONNX: (&str, &str) = (
    "onnx/model.onnx",
    "84a4d426f7e87a6bf5bf195f0bae2c4a7d15f675b23ca96f42fab8326d7a77aa",
);
#[cfg(feature = "onnx")]
const BASE_INT8: (&str, &str) = (
    "onnx/model_qint8_avx512_vnni.onnx",
    "2523551878658b305550d8759443822dbfda9ed9c8012ef2c354ba2c5b9de503",
);
#[cfg(feature = "onnx")]
const GEMMA_TOKENIZER: (&str, &str) = (
    "tokenizer.json",
    "4dda02faaf32bc91031dc8c88457ac272b00c1016cc679757d1c441b248b9c47",
);
#[cfg(feature = "onnx")]
const GEMMA_ONNX: &[(&str, &str)] = &[
    GEMMA_TOKENIZER,
    (
        "onnx/model.onnx",
        "ea91fd315a7c152d427d231746f0f811a1ac93beaba656abfdf2b24e091265e4",
    ),
    (
        "onnx/model.onnx_data",
        "ef835ae565d8695236652475903078e8ed794c7c35faf1164d78ec3238e8a88d",
    ),
];
#[cfg(feature = "onnx")]
const GEMMA_Q4: &[(&str, &str)] = &[
    GEMMA_TOKENIZER,
    (
        "onnx/model_q4.onnx",
        "ad1dfee81a70f7944b9b9d1cc6e48075b832881cf33fab2f2b248be78f3f0043",
    ),
    (
        "onnx/model_q4.onnx_data",
        "599962c3143b040de2dd05e5975be3e9091dd067cacc6a8f7186e3203bab9e02",
    ),
];

#[cfg(feature = "onnx")]
#[derive(Clone, Copy)]
struct OnnxExport {
    assets: &'static [(&'static str, &'static str)],
    dimensions: usize,
    precision: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InferenceRuntime {
    Candle,
    #[default]
    CandleStreaming,
    #[cfg(feature = "onnx")]
    OnnxCpu,
    #[cfg(feature = "onnx-gpu")]
    OnnxAuto,
    #[cfg(feature = "onnx")]
    OnnxSmallInt8,
    #[cfg(feature = "onnx")]
    OnnxBase,
    #[cfg(feature = "onnx")]
    OnnxBaseInt8,
    #[cfg(feature = "onnx")]
    OnnxGemma,
    #[cfg(feature = "onnx")]
    OnnxGemmaQ4,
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
            #[cfg(feature = "onnx")]
            Self::OnnxSmallInt8 => "onnx-small-int8",
            #[cfg(feature = "onnx")]
            Self::OnnxBase => "onnx-base",
            #[cfg(feature = "onnx")]
            Self::OnnxBaseInt8 => "onnx-base-int8",
            #[cfg(feature = "onnx")]
            Self::OnnxGemma => "onnx-gemma",
            #[cfg(feature = "onnx")]
            Self::OnnxGemmaQ4 => "onnx-gemma-q4",
        }
    }

    pub fn assets(self) -> &'static [(&'static str, &'static str)] {
        #[cfg(feature = "onnx")]
        if let Some(export) = self.onnx_export() {
            return export.assets;
        }
        ASSETS
    }

    pub fn model_source(self) -> (&'static str, &'static str) {
        #[cfg(feature = "onnx")]
        if matches!(self, Self::OnnxBase | Self::OnnxBaseInt8) {
            return (
                "intfloat/multilingual-e5-base",
                "d128750597153bb5987e10b1c3493a34e5a4502a",
            );
        }
        if self.is_gemma() {
            return (
                "onnx-community/embeddinggemma-300m-ONNX",
                "5090578d9565bb06545b4552f76e6bc2c93e4a66",
            );
        }
        (MODEL_ID, MODEL_REVISION)
    }

    pub fn precision(self) -> &'static str {
        #[cfg(feature = "onnx")]
        if let Some(export) = self.onnx_export() {
            return export.precision;
        }
        "f32"
    }

    pub fn index_config(self) -> IndexConfig {
        #[cfg(feature = "onnx")]
        if let Some(export) = self.onnx_export() {
            let (model, revision) = self.model_source();
            let revision = format!("{revision}+onnx.{}", export.assets[1].1);
            let revision = match export.assets.get(2) {
                Some((_, digest)) => format!("{revision}.{digest}"),
                None => revision,
            };
            return IndexConfig {
                model: model.into(),
                revision,
                tokenizer: export.assets[0].1.into(),
                dimensions: export.dimensions,
                preprocessing: if self.is_gemma() { 2 } else { 1 },
                normalization: if self.is_gemma() { 2 } else { 1 },
                ..reference_config()
            };
        }
        reference_config()
    }

    #[cfg(feature = "onnx")]
    fn onnx_export(self) -> Option<OnnxExport> {
        let (assets, dimensions, precision): (&'static [(_, _)], _, _) = match self {
            Self::Candle | Self::CandleStreaming => return None,
            Self::OnnxCpu => (&[TOKENIZER, ONNX], DIMENSIONS, "f32"),
            #[cfg(feature = "onnx-gpu")]
            Self::OnnxAuto => (&[TOKENIZER, ONNX], DIMENSIONS, "f32"),
            Self::OnnxSmallInt8 => (&[TOKENIZER, SMALL_INT8], DIMENSIONS, "int8"),
            Self::OnnxBase => (&[BASE_TOKENIZER, BASE_ONNX], 768, "f32"),
            Self::OnnxBaseInt8 => (&[BASE_TOKENIZER, BASE_INT8], 768, "int8"),
            Self::OnnxGemma => (GEMMA_ONNX, 768, "f32"),
            Self::OnnxGemmaQ4 => (GEMMA_Q4, 768, "q4"),
        };
        Some(OnnxExport {
            assets,
            dimensions,
            precision,
        })
    }

    fn is_gemma(self) -> bool {
        #[cfg(feature = "onnx")]
        {
            matches!(self, Self::OnnxGemma | Self::OnnxGemmaQ4)
        }
        #[cfg(not(feature = "onnx"))]
        {
            false
        }
    }

    pub fn max_tokens(self) -> usize {
        if self.is_gemma() { 2048 } else { MAX_TOKENS }
    }

    fn passage_prefix(self) -> &'static str {
        if self.is_gemma() {
            "title: none | text: "
        } else {
            "passage: "
        }
    }

    fn query_prefix(self) -> &'static str {
        if self.is_gemma() {
            "task: search result | query: "
        } else {
            "query: "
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
            #[cfg(feature = "onnx")]
            "onnx-small-int8" => Ok(Self::OnnxSmallInt8),
            #[cfg(feature = "onnx")]
            "onnx-base" => Ok(Self::OnnxBase),
            #[cfg(feature = "onnx")]
            "onnx-base-int8" => Ok(Self::OnnxBaseInt8),
            #[cfg(feature = "onnx")]
            "onnx-gemma" => Ok(Self::OnnxGemma),
            #[cfg(feature = "onnx")]
            "onnx-gemma-q4" => Ok(Self::OnnxGemmaQ4),
            #[cfg(not(feature = "onnx"))]
            "onnx-small-int8" | "onnx-base" | "onnx-base-int8" | "onnx-gemma" | "onnx-gemma-q4" => {
                Err(format!("{value} requires the onnx Cargo feature"))
            }
            _ => Err(format!("unknown inference runtime {value:?}")),
        }
    }
}

const DIMENSIONS: usize = 384;
pub const MAX_TOKENS: usize = 512;
const BATCH_SIZE: usize = 4;

pub fn reference_config() -> IndexConfig {
    IndexConfig {
        model: MODEL_ID.into(),
        revision: MODEL_REVISION.into(),
        tokenizer: TOKENIZER.1.into(),
        preprocessing: 1,
        normalization: 1,
        chunking: 1,
        chunk_variant: Default::default(),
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
    verify_runtime_assets(dir, InferenceRuntime::default())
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

pub struct PinnedEmbedder {
    assets: PathBuf,
    workers: usize,
    runtime: InferenceRuntime,
    passage_budget: usize,
    tokenizer: Option<Tokenizer>,
    model: Option<Model>,
    model_initializations: u64,
    model_initialization_ms: u64,
}

pub type E5Embedder = PinnedEmbedder;
pub type CandleEmbedder = PinnedEmbedder;

enum Model {
    Candle {
        model: Box<BertModel>,
        pool: ThreadPool,
    },
    #[cfg(feature = "onnx")]
    Onnx(onnx::OnnxModel),
}

impl PinnedEmbedder {
    pub fn new(assets: PathBuf, workers: usize) -> Self {
        Self::with_runtime(assets, workers, InferenceRuntime::default())
    }

    pub fn with_runtime(assets: PathBuf, workers: usize, runtime: InferenceRuntime) -> Self {
        Self {
            assets,
            workers: workers.max(1),
            runtime,
            passage_budget: runtime.max_tokens(),
            tokenizer: None,
            model: None,
            model_initializations: 0,
            model_initialization_ms: 0,
        }
    }

    pub fn with_chunk_variant(mut self, variant: nqt_core::ChunkVariant) -> Self {
        self.passage_budget = variant
            .passage_budget()
            .unwrap_or(self.runtime.max_tokens());
        self
    }

    fn tokenizer(&mut self) -> Result<&mut Tokenizer, String> {
        if self.tokenizer.is_none() {
            let bytes = read_verified(&self.assets, self.runtime.assets()[0])?;
            let tokenizer = Tokenizer::from_bytes(bytes)
                .map_err(|error| format!("cannot load model tokenizer: {error}"))?;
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
                let export = self.runtime.onnx_export().expect("ONNX export");
                let bytes = read_verified(&self.assets, export.assets[1])?;
                let external = export
                    .assets
                    .get(2)
                    .map(|&(name, digest)| {
                        let filename = name.strip_prefix("onnx/").expect("ONNX asset path");
                        read_verified(&self.assets, (name, digest)).map(|bytes| (filename, bytes))
                    })
                    .transpose()?;
                onnx::OnnxModel::load(
                    &bytes,
                    external,
                    self.workers,
                    self.runtime.prefers_gpu(),
                    export.dimensions,
                )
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
        let pad_id = if self.runtime.is_gemma() { 0 } else { 1 };
        let inputs = Inputs::new(encodings, pad_id);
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
        .map_err(|error| format!("model tokenization failed: {error}"))
}

struct Inputs {
    shape: (usize, usize),
    ids: Vec<u32>,
    types: Vec<u32>,
    mask: Vec<u32>,
}

impl Inputs {
    fn new(encodings: &mut [Encoding], pad_id: u32) -> Self {
        let length = encodings.iter().map(Encoding::len).max().unwrap_or(0);
        for encoding in encodings.iter_mut() {
            encoding.pad(length, pad_id, 0, "<pad>", PaddingDirection::Right);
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

impl Embedder for PinnedEmbedder {
    fn fits_passage(&mut self, text: &str) -> Result<bool, String> {
        let prefix = self.runtime.passage_prefix();
        Ok(encode(self.tokenizer()?, prefix, text)?.len() <= self.passage_budget)
    }

    fn embed_passages(&mut self, passages: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let mut embeddings = Vec::with_capacity(passages.len());
        let max_tokens = self.passage_budget;
        let prefix = self.runtime.passage_prefix();
        for batch in passages.chunks(BATCH_SIZE) {
            let tokenizer = self.tokenizer()?;
            let mut encodings = Vec::with_capacity(batch.len());
            for passage in batch {
                let encoding = encode(tokenizer, prefix, passage)?;
                if encoding.len() > max_tokens {
                    return Err(format!(
                        "passage exceeds the {max_tokens}-token model budget"
                    ));
                }
                encodings.push(encoding);
            }
            embeddings.extend(self.infer(&mut encodings)?);
        }
        Ok(embeddings)
    }

    fn embed_query(&mut self, query: &str) -> Result<Vec<f32>, String> {
        let runtime = self.runtime;
        let tokenizer = self.tokenizer()?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: runtime.max_tokens(),
                ..Default::default()
            }))
            .map_err(|error| format!("cannot configure query truncation: {error}"))?;
        let encoded = encode(tokenizer, runtime.query_prefix(), query);
        tokenizer
            .with_truncation(None)
            .map_err(|error| format!("cannot reset tokenizer: {error}"))?;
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
