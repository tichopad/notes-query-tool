use anyhow::{bail, ensure, Context, Result};
use clap::{Args, ValueEnum};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::time::Duration;

#[derive(Clone, Debug, ValueEnum)]
pub enum Provider {
    Lexical,
    Local,
    Remote,
}

#[derive(Args)]
pub struct EmbeddingOptions {
    #[arg(long, value_enum, default_value = "local")]
    provider: Provider,
    /// Local: BAAI/bge-small-en-v1.5 or intfloat/multilingual-e5-small.
    #[arg(long)]
    model: Option<String>,
    /// Full OpenAI-compatible embeddings URL (required for remote).
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long, default_value_os_t = default_cache_dir())]
    cache_dir: std::path::PathBuf,
}

fn default_cache_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("nqt-poc")
}

pub struct Embeddings {
    options: EmbeddingOptions,
    model_id: String,
    #[cfg(feature = "local")]
    local: Option<fastembed::TextEmbedding>,
    client: Option<Client>,
}

#[derive(Deserialize)]
struct Response {
    data: Vec<RemoteVector>,
}

#[derive(Deserialize)]
struct RemoteVector {
    index: usize,
    embedding: Vec<f32>,
}

impl Embeddings {
    pub fn new(options: EmbeddingOptions) -> Result<Self> {
        let model_id = match options.provider {
            Provider::Lexical => "lexical".to_owned(),
            Provider::Local => options
                .model
                .clone()
                .unwrap_or_else(|| "BAAI/bge-small-en-v1.5".to_owned()),
            Provider::Remote => {
                ensure!(options.endpoint.is_some(), "--endpoint required for remote");
                options
                    .model
                    .clone()
                    .context("--model required for remote")?
            }
        };
        Ok(Self {
            options,
            model_id,
            #[cfg(feature = "local")]
            local: None,
            client: None,
        })
    }

    pub fn identity(&self) -> String {
        // Providers can serve different weights under the same model name.
        format!(
            "poc-v1:{:?}:{}:{}",
            self.options.provider,
            self.options.endpoint.as_deref().unwrap_or(""),
            self.model_id
        )
    }

    pub fn embed(&mut self, texts: &[String], query: bool) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() || matches!(self.options.provider, Provider::Lexical) {
            return Ok(vec![]);
        }
        let vectors = match self.options.provider {
            Provider::Lexical => unreachable!(),
            Provider::Remote => {
                if self.client.is_none() {
                    self.client = Some(
                        Client::builder()
                            .timeout(Duration::from_secs(120))
                            .build()?,
                    );
                }
                let mut vectors = Vec::with_capacity(texts.len());
                for batch in texts.chunks(32) {
                    let mut request = self
                        .client
                        .as_ref()
                        .unwrap()
                        .post(self.options.endpoint.as_ref().unwrap())
                        .json(&serde_json::json!({"model": self.model_id, "input": batch}));
                    if let Ok(key) = std::env::var("NQT_EMBEDDING_API_KEY") {
                        request = request.bearer_auth(key);
                    }
                    let response = request.send()?.error_for_status()?.json::<Response>()?;
                    vectors.extend(order_response(response, batch.len())?);
                }
                vectors
            }
            Provider::Local => self.embed_local(texts, query)?,
        };
        validate_vectors(&vectors, texts.len())?;
        Ok(vectors)
    }

    #[cfg(feature = "local")]
    fn embed_local(&mut self, texts: &[String], query: bool) -> Result<Vec<Vec<f32>>> {
        use fastembed::{EmbeddingModel, TextEmbedding, TextInitOptions};
        let model = match self.model_id.as_str() {
            "BAAI/bge-small-en-v1.5" => EmbeddingModel::BGESmallENV15,
            "intfloat/multilingual-e5-small" => EmbeddingModel::MultilingualE5Small,
            _ => bail!("unsupported local model; use BAAI/bge-small-en-v1.5 or intfloat/multilingual-e5-small"),
        };
        if self.local.is_none() {
            self.local = Some(TextEmbedding::try_new(
                TextInitOptions::new(model)
                    .with_cache_dir(self.options.cache_dir.clone())
                    .with_intra_threads(4)
                    .with_show_download_progress(true),
            )?);
        }
        let prefix = match (self.model_id.as_str(), query) {
            ("intfloat/multilingual-e5-small", true) => "query: ",
            ("intfloat/multilingual-e5-small", false) => "passage: ",
            (_, true) => "Represent this sentence for searching relevant passages: ",
            _ => "",
        };
        let input: Vec<String> = texts.iter().map(|t| format!("{prefix}{t}")).collect();
        Ok(self.local.as_mut().unwrap().embed(input, Some(32))?)
    }

    #[cfg(not(feature = "local"))]
    fn embed_local(&mut self, _: &[String], _: bool) -> Result<Vec<Vec<f32>>> {
        bail!("local inference requires building with the default 'local' feature")
    }
}

fn order_response(mut response: Response, count: usize) -> Result<Vec<Vec<f32>>> {
    ensure!(
        response.data.len() == count,
        "embedding response count mismatch"
    );
    response.data.sort_by_key(|row| row.index);
    ensure!(
        response
            .data
            .iter()
            .enumerate()
            .all(|(i, row)| i == row.index),
        "embedding response has missing or duplicate indices"
    );
    Ok(response.data.into_iter().map(|row| row.embedding).collect())
}

fn validate_vectors(vectors: &[Vec<f32>], count: usize) -> Result<()> {
    ensure!(vectors.len() == count, "embedding count mismatch");
    let dims = vectors.first().map_or(0, Vec::len);
    ensure!(dims > 0, "empty embedding");
    for vector in vectors {
        ensure!(vector.len() == dims, "embedding dimensions differ");
        ensure!(vector.iter().all(|v| v.is_finite()), "non-finite embedding");
        let norm: f64 = vector.iter().map(|&v| f64::from(v).powi(2)).sum();
        ensure!(norm > 0.0, "zero embedding");
    }
    Ok(())
}
