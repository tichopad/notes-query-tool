use serde::{Deserialize, Serialize};

use crate::ChunkVariant;

/// Versions that determine whether an index can be used by an engine.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct IndexConfig {
    pub model: String,
    pub revision: String,
    pub tokenizer: String,
    pub preprocessing: u32,
    pub normalization: u32,
    pub chunking: u32,
    #[serde(default, skip_serializing_if = "ChunkVariant::is_reference")]
    pub chunk_variant: ChunkVariant,
    pub dimensions: usize,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub enum SourceEvent {
    Source(Source),
    /// Discovery was incomplete. Unseen sources must be retained for this synchronization.
    Incomplete(String),
}

pub fn source_revision(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Query {
    pub text: String,
    pub hints: Vec<String>,
    pub require: Vec<String>,
    pub exclude: Vec<String>,
    pub limit: usize,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            text: String::new(),
            hints: Vec::new(),
            require: Vec::new(),
            exclude: Vec::new(),
            limit: 10,
        }
    }
}

/// A half-open byte range in the exact UTF-8 bytes of the indexed revision.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Location {
    pub source_id: String,
    pub revision: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SearchResult {
    pub text: String,
    pub locations: Vec<Location>,
    /// Fusion rank score, not a relevance probability.
    pub score: f64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct SyncReport {
    pub seen: u64,
    pub changed: u64,
    pub unchanged: u64,
    pub deleted: u64,
    pub embedded: u64,
    pub reused: u64,
    pub model_initializations: u64,
    pub model_initialization_ms: u64,
    /// Total issues, including those omitted from the bounded diagnostic sample.
    #[serde(default)]
    pub issue_count: u64,
    pub issues: Vec<String>,
    pub chunk_ms: u64,
    pub embedding_ms: u64,
}
