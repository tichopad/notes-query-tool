use std::cmp::{Ordering, Reverse};
use std::collections::BTreeSet;

use nqt_core::{Query, eligible};
use rusqlite::Connection;

use crate::EngineError;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VectorSearch {
    #[default]
    Rust,
    #[cfg(feature = "sqlite-vec")]
    SqliteVec,
}

impl VectorSearch {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "exact-rust",
            #[cfg(feature = "sqlite-vec")]
            Self::SqliteVec => "sqlite-vec-v0.1.7",
        }
    }

    pub(crate) fn prepare(self, _connection: &Connection) -> Result<(), EngineError> {
        match self {
            Self::Rust => Ok(()),
            #[cfg(feature = "sqlite-vec")]
            Self::SqliteVec => sqlite_vec::register(_connection),
        }
    }

    pub(crate) fn initialize(
        self,
        _connection: &Connection,
        _dimensions: usize,
    ) -> Result<(), EngineError> {
        match self {
            Self::Rust => Ok(()),
            #[cfg(feature = "sqlite-vec")]
            Self::SqliteVec => sqlite_vec::initialize(_connection, _dimensions),
        }
    }

    pub(crate) fn check(self, connection: &Connection) -> Result<(), EngineError> {
        let has_vec0: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'vector_index')",
            [],
            |row| row.get(0),
        )?;
        if has_vec0 != (self != Self::Rust) {
            return Err(EngineError::InvalidIndex("vector search backend differs"));
        }
        Ok(())
    }
}

pub(crate) struct Neighbor {
    pub id: i64,
    pub score: f64,
}

pub(crate) fn neighbors(
    backend: VectorSearch,
    connection: &Connection,
    query: &Query,
    embedding: &[f32],
    limit: usize,
    min_score: f64,
) -> Result<Vec<Neighbor>, EngineError> {
    match backend {
        VectorSearch::Rust => scan(connection, query, embedding, limit, min_score, false),
        #[cfg(feature = "sqlite-vec")]
        VectorSearch::SqliteVec => {
            sqlite_vec::neighbors(connection, query, embedding, limit, min_score)
        }
    }
}

fn scan(
    connection: &Connection,
    query: &Query,
    embedding: &[f32],
    limit: usize,
    min_score: f64,
    sqlite_cosine: bool,
) -> Result<Vec<Neighbor>, EngineError> {
    let score_column = if sqlite_cosine {
        "1.0 - vec_distance_cosine(embeddings.vector, ?)"
    } else {
        "embeddings.vector"
    };
    let mut statement = connection.prepare(&format!(
        "SELECT chunks.passage_id, passages.text, {score_column}
         FROM chunks INDEXED BY chunk_passage
         CROSS JOIN passages ON passages.id = chunks.passage_id
         CROSS JOIN embeddings ON embeddings.id = chunks.embedding_id
         GROUP BY chunks.passage_id, chunks.embedding_id
         ORDER BY chunks.passage_id, chunks.embedding_id"
    ))?;
    let mut rows = if sqlite_cosine {
        statement.query([vector_bytes(embedding)])?
    } else {
        statement.query([])?
    };
    let mut best = BTreeSet::new();
    let mut current = None;
    while let Some(row) = rows.next()? {
        let id = row.get::<_, i64>(0)?;
        if current
            .as_ref()
            .is_none_or(|(passage, _, _)| id != *passage)
        {
            add_neighbor(&mut best, current, limit, min_score);
            let text = row.get::<_, String>(1)?;
            current = Some((id, eligible(&text, query), f64::NEG_INFINITY));
        }
        if let Some((_, true, similarity)) = current.as_mut() {
            let score = if sqlite_cosine {
                row.get(2)?
            } else {
                let bytes = row
                    .get_ref(2)?
                    .as_blob()
                    .map_err(|_| EngineError::InvalidIndex("embedding is not binary"))?;
                dot(bytes, embedding)?
            };
            if !score.is_finite() {
                return Err(EngineError::InvalidIndex("non-finite stored embedding"));
            }
            *similarity = similarity.max(score);
        }
    }
    add_neighbor(&mut best, current, limit, min_score);
    Ok(best
        .into_iter()
        .rev()
        .map(|(Score(score), Reverse(id))| Neighbor { id, score })
        .collect())
}

fn vector_bytes(vector: &[f32]) -> Vec<u8> {
    vector
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn dot(bytes: &[u8], query: &[f32]) -> Result<f64, EngineError> {
    if bytes.len() != std::mem::size_of_val(query) {
        return Err(EngineError::InvalidIndex("incorrect embedding size"));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .zip(query)
        .map(|(&bytes, &query)| f64::from(f32::from_le_bytes(bytes)) * f64::from(query))
        .sum())
}

#[derive(PartialEq)]
struct Score(f64);

impl Eq for Score {}

impl PartialOrd for Score {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Score {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .partial_cmp(&other.0)
            .expect("only finite scores are stored")
    }
}

fn add_neighbor(
    best: &mut BTreeSet<(Score, Reverse<i64>)>,
    candidate: Option<(i64, bool, f64)>,
    limit: usize,
    min_score: f64,
) {
    if let Some((id, true, similarity)) = candidate
        && similarity.is_finite()
        && similarity >= min_score
    {
        best.insert((Score(similarity), Reverse(id)));
        if best.len() > limit {
            best.pop_first();
        }
    }
}

#[cfg(feature = "sqlite-vec")]
mod sqlite_vec;
