use std::collections::HashMap;
use std::path::Path;

use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde::Serialize;

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub path: String,
    pub content: String,
    pub score: f64,
}

pub fn open(path: &Path) -> Result<Store> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS documents (
             id INTEGER PRIMARY KEY,
             path TEXT NOT NULL UNIQUE,
             hash TEXT NOT NULL DEFAULT '',
             model TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS chunks (
             id INTEGER PRIMARY KEY,
             document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
             ordinal INTEGER NOT NULL,
             content TEXT NOT NULL,
             vector BLOB NOT NULL,
             dimensions INTEGER NOT NULL,
             UNIQUE(document_id, ordinal)
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(content);",
    )?;
    Ok(Store { conn })
}

impl Store {
    pub fn index(
        &mut self,
        source: &str,
        chunks: &[String],
        model: &str,
        vectors: &[Vec<f32>],
    ) -> Result<()> {
        if !vectors.is_empty() && chunks.len() != vectors.len() {
            bail!("each chunk must have one vector");
        }
        let dimensions = vectors.first().map_or(0, Vec::len);
        if vectors
            .iter()
            .any(|v| v.len() != dimensions || v.iter().any(|n| !n.is_finite()))
        {
            bail!("vectors must have consistent dimensions and finite values");
        }

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO documents(path, model) VALUES (?1, ?2)
             ON CONFLICT(path) DO UPDATE SET model = excluded.model, hash = ''",
            params![source, model],
        )?;
        let document_id: i64 = tx.query_row(
            "SELECT id FROM documents WHERE path = ?1",
            params![source],
            |row| row.get(0),
        )?;
        tx.execute(
            "DELETE FROM chunks_fts WHERE rowid IN
             (SELECT id FROM chunks WHERE document_id = ?1)",
            params![document_id],
        )?;
        tx.execute(
            "DELETE FROM chunks WHERE document_id = ?1",
            params![document_id],
        )?;
        for (ordinal, content) in chunks.iter().enumerate() {
            let vector = vectors.get(ordinal).map(Vec::as_slice).unwrap_or(&[]);
            let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
            tx.execute(
                "INSERT INTO chunks(document_id, ordinal, content, vector, dimensions)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    document_id,
                    ordinal as i64,
                    content,
                    bytes,
                    dimensions as i64
                ],
            )?;
            tx.execute(
                "INSERT INTO chunks_fts(rowid, content) VALUES (?1, ?2)",
                params![tx.last_insert_rowid(), content],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn unchanged(&self, source: &str, hash: &str, model: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM documents WHERE path = ?1 AND hash = ?2 AND model = ?3
             )",
            params![source, hash, model],
            |row| row.get(0),
        )?)
    }

    pub fn set_hash(&mut self, source: &str, hash: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE documents SET hash = ?1 WHERE path = ?2",
            params![hash, source],
        )?;
        Ok(())
    }

    pub fn search(
        &self,
        text: &str,
        vector: Option<&[f32]>,
        model: &str,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let candidate_limit = limit.saturating_mul(10).max(100).min(i64::MAX as usize);
        let mut scores: HashMap<i64, Hit> = HashMap::new();
        let query = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|token| !token.is_empty())
            .map(|token| format!("\"{token}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        if !query.is_empty() {
            let mut statement = self.conn.prepare(
                "SELECT c.id, d.path, c.content
                 FROM chunks_fts
                 JOIN chunks c ON c.id = chunks_fts.rowid
                 JOIN documents d ON d.id = c.document_id
                 WHERE chunks_fts MATCH ?1
                 ORDER BY bm25(chunks_fts), c.id LIMIT ?2",
            )?;
            let rows = statement.query_map(params![query, candidate_limit as i64], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for (rank, row) in rows.enumerate() {
                let (id, path, content) = row?;
                scores.insert(
                    id,
                    Hit {
                        path,
                        content,
                        score: 1.0 / (60.0 + rank as f64 + 1.0),
                    },
                );
            }
        }

        if let Some(vector) = vector {
            if vector.iter().any(|v| !v.is_finite()) {
                bail!("query vector must contain only finite values");
            }
            let query_norm = norm(vector);
            if !vector.is_empty() && query_norm > 0.0 {
                let mut statement = self.conn.prepare(
                    "SELECT c.id, d.path, c.content, c.vector
                     FROM chunks c JOIN documents d ON d.id = c.document_id
                     WHERE d.model = ?1 AND c.dimensions = ?2",
                )?;
                let rows = statement.query_map(params![model, vector.len() as i64], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                    ))
                })?;
                let mut dense = Vec::new();
                for row in rows {
                    let (id, path, content, bytes) = row?;
                    if bytes.len() / 4 != vector.len() || bytes.len() % 4 != 0 {
                        continue;
                    }
                    let values: Vec<f32> = bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect();
                    let value_norm = norm(&values);
                    if value_norm == 0.0 || values.iter().any(|v| !v.is_finite()) {
                        continue;
                    }
                    let dot: f64 = vector
                        .iter()
                        .zip(&values)
                        .map(|(&a, &b)| f64::from(a) * f64::from(b))
                        .sum();
                    dense.push((id, path, content, dot / (query_norm * value_norm)));
                }
                dense.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
                dense.truncate(candidate_limit);
                for (rank, (id, path, content, _)) in dense.into_iter().enumerate() {
                    let hit = scores.entry(id).or_insert(Hit {
                        path,
                        content,
                        score: 0.0,
                    });
                    hit.score += 1.0 / (60.0 + rank as f64 + 1.0);
                }
            }
        }

        let mut files: HashMap<String, Hit> = HashMap::new();
        for hit in scores.into_values() {
            let best = files.entry(hit.path.clone()).or_insert_with(|| Hit {
                path: hit.path.clone(),
                content: hit.content.clone(),
                score: hit.score,
            });
            if hit.score > best.score || (hit.score == best.score && hit.content < best.content) {
                *best = hit;
            }
        }
        let mut hits: Vec<_> = files.into_values().collect();
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.path.cmp(&b.path))
        });
        hits.truncate(limit);
        Ok(hits)
    }
}

fn norm(vector: &[f32]) -> f64 {
    vector
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Store {
        open(Path::new(":memory:")).unwrap()
    }

    fn add(store: &mut Store, path: &str, content: &str, model: &str, vector: Vec<f32>) {
        store
            .index(path, &[content.to_owned()], model, &[vector])
            .unwrap();
    }

    #[test]
    fn lexical_quotes_tokens_and_supports_unicode() -> Result<()> {
        let mut store = memory();
        add(&mut store, "one.md", "café retrieval", "m", vec![1.0]);
        let hits = store.search("café\" OR (missing):*", None, "m", 10)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "one.md");
        assert!(store.search("\"():*", None, "m", 10)?.is_empty());
        Ok(())
    }

    #[test]
    fn vector_uses_cosine_and_checks_dimensions() -> Result<()> {
        let mut store = memory();
        add(&mut store, "near.md", "near", "m", vec![2.0, 0.0]);
        add(&mut store, "far.md", "far", "m", vec![0.0, 1.0]);
        add(&mut store, "wrong.md", "wrong", "m", vec![1.0]);
        let hits = store.search("", Some(&[1.0, 0.0]), "m", 10)?;
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].path, "near.md");
        Ok(())
    }

    #[test]
    fn isolates_models_and_tracks_hashes() -> Result<()> {
        let mut store = memory();
        add(&mut store, "a.md", "shared", "a", vec![1.0]);
        add(&mut store, "b.md", "shared", "b", vec![1.0]);
        store.set_hash("a.md", "hash")?;
        assert!(store.unchanged("a.md", "hash", "a")?);
        assert!(!store.unchanged("a.md", "hash", "b")?);
        let hits = store.search("", Some(&[1.0]), "a", 10)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "a.md");
        assert_eq!(store.search("shared", None, "other", 10)?.len(), 2);
        Ok(())
    }

    #[test]
    fn lexical_index_accepts_empty_vectors() -> Result<()> {
        let mut store = memory();
        store.index(
            "lexical.md",
            &["first target".into(), "second target".into()],
            "lexical",
            &[],
        )?;
        assert_eq!(store.search("target", None, "other", 10)?.len(), 1);
        assert!(store.search("", Some(&[1.0]), "lexical", 10)?.is_empty());
        let empty_chunks: i64 = store.conn.query_row(
            "SELECT count(*) FROM chunks WHERE dimensions = 0 AND length(vector) = 0",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(empty_chunks, 2);
        Ok(())
    }

    #[test]
    fn replacement_is_atomic_even_after_deletion() -> Result<()> {
        let mut store = memory();
        add(&mut store, "a.md", "original", "old", vec![1.0]);
        store.set_hash("a.md", "saved")?;
        store.conn.execute_batch(
            "CREATE TRIGGER reject_chunk BEFORE INSERT ON chunks
             WHEN NEW.content = 'reject'
             BEGIN SELECT RAISE(ABORT, 'rejected'); END;",
        )?;
        assert!(store
            .index(
                "a.md",
                &["replacement".into(), "reject".into()],
                "new",
                &[vec![1.0], vec![1.0]],
            )
            .is_err());
        assert!(store.unchanged("a.md", "saved", "old")?);
        assert_eq!(store.search("original", None, "old", 10)?.len(), 1);
        assert!(store.search("replacement", None, "new", 10)?.is_empty());
        add(&mut store, "a.md", "replacement", "new", vec![1.0]);
        assert!(store.search("original", None, "old", 10)?.is_empty());
        assert_eq!(store.search("replacement", None, "new", 10)?.len(), 1);
        assert!(!store.unchanged("a.md", "saved", "new")?);
        Ok(())
    }

    #[test]
    fn fusion_returns_only_best_chunk_per_file() -> Result<()> {
        let mut store = memory();
        store.index(
            "a.md",
            &["target".into(), "target target".into()],
            "m",
            &[vec![1.0, 0.0], vec![0.0, 1.0]],
        )?;
        let hits = store.search("target", Some(&[1.0, 0.0]), "m", 10)?;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].score > 1.0 / 61.0);
        assert!(store.search("target", None, "m", 0)?.is_empty());
        Ok(())
    }
}
