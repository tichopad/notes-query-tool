use std::collections::HashSet;
use std::time::Instant;

use nqt_core::{
    Chunk, IndexConfig, Source, SourceEvent, SyncReport, chunk_with_variant, lexical_terms,
    source_revision,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{Embedder, Engine, EngineError, check_config, store};

const EMBEDDING_BATCH: usize = 16;
const ISSUE_SAMPLE_LIMIT: usize = 32;
const CLEANUP_BATCH: usize = 128;

impl Engine {
    /// Commit successful files from one scan. Remove unseen files only after a complete scan.
    pub fn sync(
        &mut self,
        sources: impl IntoIterator<Item = SourceEvent>,
    ) -> Result<SyncReport, EngineError> {
        self.sync_with_progress(sources, |_| {})
    }

    /// Report cumulative counts after each source, before final cleanup.
    pub fn sync_with_progress(
        &mut self,
        sources: impl IntoIterator<Item = SourceEvent>,
        progress: impl FnMut(&SyncReport),
    ) -> Result<SyncReport, EngineError> {
        let _lock = store::writer_lock(&self.path)?;
        self.sync_locked(sources, progress)
    }

    pub(crate) fn sync_locked(
        &mut self,
        sources: impl IntoIterator<Item = SourceEvent>,
        mut progress: impl FnMut(&SyncReport),
    ) -> Result<SyncReport, EngineError> {
        store::check_journal_mode(&self.connection)?;
        check_config(&self.config, store::require_config(&self.connection)?)?;
        self.connection.execute_batch(
            "
            CREATE TEMP TABLE IF NOT EXISTS seen (id TEXT PRIMARY KEY) WITHOUT ROWID;
            DELETE FROM seen;
            ",
        )?;

        let mut report = SyncReport::default();
        let initializations = self.embedder.model_initializations();
        let initialization_ms = self.embedder.model_initialization_ms();
        for event in sources {
            match event {
                SourceEvent::Source(source) => {
                    report.seen += 1;
                    match self.sync_source(&source, &mut report) {
                        Err(EngineError::Inference(issue)) => {
                            record_issue(&mut report, format!("{}: {issue}", source.id));
                        }
                        result => result?,
                    }
                    progress(&report);
                }
                SourceEvent::Incomplete(issue) => record_issue(&mut report, issue),
            }
        }

        if report.issue_count == 0 {
            report.deleted = delete_unseen(&mut self.connection)?;
        }
        // Orphaned inputs don't depend on discovery completeness; reclaim them always.
        remove_unused_embeddings(&mut self.connection)?;
        report.model_initializations = self
            .embedder
            .model_initializations()
            .saturating_sub(initializations);
        report.model_initialization_ms = self
            .embedder
            .model_initialization_ms()
            .saturating_sub(initialization_ms);
        Ok(report)
    }

    fn sync_source(&mut self, source: &Source, report: &mut SyncReport) -> Result<(), EngineError> {
        self.connection
            .prepare_cached("INSERT OR IGNORE INTO temp.seen (id) VALUES (?)")?
            .execute([&source.id])?;
        let revision = source_revision(&source.text);
        let previous: Option<String> = self
            .connection
            .prepare_cached("SELECT revision FROM sources WHERE id = ?")?
            .query_row([&source.id], |row| row.get(0))
            .optional()?;
        if previous.as_deref() == Some(&revision) {
            report.unchanged += 1;
            return Ok(());
        }

        let identical: Option<String> = self
            .connection
            .prepare_cached("SELECT id FROM sources WHERE revision = ? LIMIT 1")?
            .query_row([&revision], |row| row.get(0))
            .optional()?;
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM chunks WHERE source_id = ?", [&source.id])?;
        transaction.execute(
            "INSERT INTO sources (id, revision) VALUES (?1, ?2)
             ON CONFLICT (id) DO UPDATE SET revision = excluded.revision",
            params![source.id, revision],
        )?;

        let (embedded, reused) = if let Some(other_id) = identical {
            let copied = transaction.execute(
                "INSERT INTO chunks (source_id, start, end, passage_id, embedding_id)
                 SELECT ?1, start, end, passage_id, embedding_id FROM chunks WHERE source_id = ?2",
                params![source.id, other_id],
            )?;
            (0, copied as u64)
        } else {
            index_chunks(
                &transaction,
                self.embedder.as_mut(),
                &self.config,
                source,
                report,
            )?
        };
        transaction.commit()?;
        report.changed += 1;
        report.embedded += embedded;
        report.reused += reused;
        Ok(())
    }
}

fn record_issue(report: &mut SyncReport, issue: String) {
    report.issue_count += 1;
    if report.issues.len() < ISSUE_SAMPLE_LIMIT {
        report.issues.push(issue);
    }
}

fn index_chunks(
    transaction: &Transaction<'_>,
    embedder: &mut dyn Embedder,
    config: &IndexConfig,
    source: &Source,
    report: &mut SyncReport,
) -> Result<(u64, u64), EngineError> {
    let start = Instant::now();
    let chunks = chunk_with_variant(&source.text, config.chunk_variant, |input| {
        embedder.fits_passage(input)
    });
    report.chunk_ms += elapsed_ms(start);
    let chunks = chunks.map_err(EngineError::Inference)?;
    let mut embedded = 0;
    for batch in chunks.chunks(EMBEDDING_BATCH) {
        embedded += fill_embeddings(transaction, embedder, config, batch, report)?;
        for chunk in batch {
            let text = source
                .text
                .get(chunk.start..chunk.end)
                .ok_or(EngineError::InvalidIndex("chunk is outside the source"))?;
            let passage = passage_id(transaction, text)?;
            transaction
                .prepare_cached(
                    "INSERT INTO chunks (source_id, start, end, passage_id, embedding_id)
                     SELECT ?1, ?2, ?3, ?4, id FROM embeddings WHERE input = ?5",
                )?
                .execute(params![
                    source.id,
                    chunk.start,
                    chunk.end,
                    passage,
                    chunk.input
                ])?;
        }
    }
    Ok((embedded, chunks.len() as u64 - embedded))
}

fn fill_embeddings(
    transaction: &Transaction<'_>,
    embedder: &mut dyn Embedder,
    config: &IndexConfig,
    chunks: &[Chunk],
    report: &mut SyncReport,
) -> Result<u64, EngineError> {
    let mut lookup = transaction.prepare_cached("SELECT id FROM embeddings WHERE input = ?")?;
    let mut inputs = Vec::new();
    let mut pending = HashSet::new();
    for chunk in chunks {
        if pending.insert(&chunk.input)
            && lookup
                .query_row([&chunk.input], |_| Ok(()))
                .optional()?
                .is_none()
        {
            inputs.push(chunk.input.clone());
        }
    }
    if inputs.is_empty() {
        return Ok(0);
    }

    let start = Instant::now();
    let vectors = embedder.embed_passages(&inputs);
    report.embedding_ms += elapsed_ms(start);
    let vectors = vectors.map_err(EngineError::Inference)?;
    if inputs.len() != vectors.len() {
        return Err(EngineError::Inference(format!(
            "expected {} passage embeddings, got {}",
            inputs.len(),
            vectors.len()
        )));
    }
    let mut insert =
        transaction.prepare_cached("INSERT INTO embeddings (input, vector) VALUES (?, ?)")?;
    for (input, vector) in inputs.iter().zip(vectors) {
        let vector =
            store::normalized(vector, config.dimensions).map_err(EngineError::Inference)?;
        let bytes: Vec<u8> = vector.into_iter().flat_map(f32::to_le_bytes).collect();
        insert.execute(params![input, bytes])?;
    }
    Ok(inputs.len() as u64)
}

fn passage_id(connection: &Connection, text: &str) -> Result<i64, EngineError> {
    if let Some(id) = connection
        .prepare_cached("SELECT id FROM passages WHERE text = ?")?
        .query_row([text], |row| row.get(0))
        .optional()?
    {
        return Ok(id);
    }
    connection
        .prepare_cached("INSERT INTO passages (text) VALUES (?)")?
        .execute([text])?;
    let id = connection.last_insert_rowid();
    connection
        .prepare_cached("INSERT INTO lexical (rowid, terms) VALUES (?, ?)")?
        .execute(params![id, lexical_terms(text).join(" ")])?;
    Ok(id)
}

fn delete_unseen(connection: &mut Connection) -> Result<u64, EngineError> {
    let mut deleted = 0;
    let mut first = String::new();
    loop {
        let transaction = connection.transaction()?;
        let ids = transaction
            .prepare_cached(
                "SELECT id FROM sources WHERE id >= ?1
                 AND NOT EXISTS (SELECT 1 FROM temp.seen WHERE seen.id = sources.id)
                 ORDER BY id LIMIT ?2",
            )?
            .query_map(params![first, CLEANUP_BATCH], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        {
            let mut statement = transaction.prepare_cached("DELETE FROM sources WHERE id = ?")?;
            for id in &ids {
                deleted += statement.execute([id])? as u64;
            }
        }
        transaction.commit()?;
        if ids.len() < CLEANUP_BATCH {
            break;
        }
        first = ids.into_iter().last().expect("full batch has a last id");
    }
    Ok(deleted)
}

fn remove_unused_embeddings(connection: &mut Connection) -> Result<(), EngineError> {
    let mut first = i64::MIN;
    loop {
        let transaction = connection.transaction()?;
        let ids = transaction
            .prepare_cached(
                "SELECT id FROM embeddings WHERE id >= ?1
                 AND NOT EXISTS (SELECT 1 FROM chunks WHERE embedding_id = embeddings.id)
                 ORDER BY id LIMIT ?2",
            )?
            .query_map(params![first, CLEANUP_BATCH], |row| row.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        {
            let mut statement =
                transaction.prepare_cached("DELETE FROM embeddings WHERE id = ?")?;
            for id in &ids {
                statement.execute([id])?;
            }
        }
        transaction.commit()?;
        if ids.len() < CLEANUP_BATCH {
            return Ok(());
        }
        first = *ids.last().expect("full batch has a last id");
    }
}

pub(crate) fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}
