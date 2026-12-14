use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use nqt_core::IndexConfig;
use rayon::{ThreadPool, ThreadPoolBuilder};
use sha2::{Digest, Sha256};
use tokenizers::{Encoding, PaddingDirection, Tokenizer, TruncationParams};

use crate::Embedder;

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
    for (name, expected) in ASSETS {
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

pub struct CandleEmbedder {
    assets: PathBuf,
    workers: usize,
    tokenizer: Option<Tokenizer>,
    model: Option<BertModel>,
    model_initialization_ms: u64,
    pool: Option<ThreadPool>,
}

impl CandleEmbedder {
    pub fn new(assets: PathBuf, workers: usize) -> Self {
        Self {
            assets,
            workers: workers.max(1),
            tokenizer: None,
            model: None,
            model_initialization_ms: 0,
            pool: None,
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

    fn infer(&mut self, encodings: &mut [Encoding]) -> Result<Vec<Vec<f32>>, String> {
        if self.pool.is_none() {
            self.pool = Some(
                ThreadPoolBuilder::new()
                    .num_threads(self.workers)
                    .build()
                    .map_err(|error| format!("cannot start Candle CPU workers: {error}"))?,
            );
        }
        if self.model.is_none() {
            let started = Instant::now();
            let config: Config = serde_json::from_slice(&read_verified(&self.assets, CONFIG)?)
                .map_err(|error| format!("cannot load E5 configuration: {error}"))?;
            let weights = read_verified(&self.assets, WEIGHTS)?;
            let model = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)
                .and_then(|weights| BertModel::load(weights, &config))
                .map_err(|error| format!("cannot load E5 weights: {error}"))?;
            self.model = Some(model);
            self.model_initialization_ms = started.elapsed().as_millis() as u64;
        }
        let model = self.model.as_ref().expect("model initialized");
        let pool = self.pool.as_ref().expect("worker pool initialized");
        // Candle's CPU kernels use the active Rayon pool.
        pool.install(|| forward(model, encodings))
            .map_err(|error| format!("E5 inference failed: {error}"))
    }
}

fn encode(tokenizer: &Tokenizer, prefix: &str, text: &str) -> Result<Encoding, String> {
    tokenizer
        .encode(format!("{prefix}{text}"), true)
        .map_err(|error| format!("E5 tokenization failed: {error}"))
}

fn forward(model: &BertModel, encodings: &mut [Encoding]) -> candle_core::Result<Vec<Vec<f32>>> {
    let length = encodings.iter().map(Encoding::len).max().unwrap_or(0);
    for encoding in encodings.iter_mut() {
        // The pinned XLM-R tokenizer uses id 1 for <pad>.
        encoding.pad(length, 1, 0, "<pad>", PaddingDirection::Right);
    }
    let shape = (encodings.len(), length);
    let ids = encodings
        .iter()
        .flat_map(|encoding| encoding.get_ids())
        .copied()
        .collect();
    let types = encodings
        .iter()
        .flat_map(|encoding| encoding.get_type_ids())
        .copied()
        .collect();
    let mask = encodings
        .iter()
        .flat_map(|encoding| encoding.get_attention_mask())
        .copied()
        .collect();
    let ids = Tensor::from_vec(ids, shape, &Device::Cpu)?;
    let types = Tensor::from_vec(types, shape, &Device::Cpu)?;
    let mask = Tensor::from_vec(mask, shape, &Device::Cpu)?;
    let hidden = model.forward(&ids, &types, Some(&mask))?;

    let mask = mask.to_dtype(DType::F32)?;
    let included = hidden.broadcast_mul(&mask.unsqueeze(2)?)?;
    let pooled = included.sum(1)?.broadcast_div(&mask.sum_keepdim(1)?)?;
    let lengths = pooled.sqr()?.sum_keepdim(1)?.sqrt()?;
    pooled.broadcast_div(&lengths)?.to_vec2()
}

impl Embedder for CandleEmbedder {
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
        u64::from(self.model.is_some())
    }

    fn model_initialization_ms(&self) -> u64 {
        self.model_initialization_ms
    }
}
