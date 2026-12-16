mod embedding;
pub mod model;
mod query;
mod store;
mod sync;
mod vector;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use embedding::Embedder;
use nqt_core::{IndexConfig, SourceEvent, SyncReport};
pub use query::{
    Candidate, ExperimentOptions, LexicalAdmission, MIN_CANDIDATES, QueryDiagnostics, QueryTimings,
    min_cosine, parse_min_cosine,
};
use rusqlite::Connection;
use rusqlite::backup::{Backup, StepResult};
pub use vector::VectorSearch;

pub struct Engine {
    path: PathBuf,
    connection: Connection,
    config: IndexConfig,
    embedder: Box<dyn Embedder>,
    vector_search: VectorSearch,
}

impl Engine {
    pub fn inference_device(&self) -> Option<&'static str> {
        self.embedder.inference_device()
    }

    /// Open or create an index with the requested configuration.
    pub fn open(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
    ) -> Result<Self, EngineError> {
        Self::open_with_search(path, config, embedder, VectorSearch::Rust)
    }

    pub fn open_with_search(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
        vector_search: VectorSearch,
    ) -> Result<Self, EngineError> {
        validate_config(&config)?;
        let path = store::index_path(path)?;
        if path.try_exists()? {
            let connection = store::connect(&path)?;
            vector_search.prepare(&connection)?;
            let stored = {
                let snapshot = connection.unchecked_transaction()?;
                let stored = store::stored_config(&snapshot)?;
                if stored.is_some() {
                    vector_search.check(&snapshot)?;
                }
                stored
            };
            if let Some(stored) = stored {
                check_config(&config, stored)?;
                return Ok(Self {
                    path,
                    connection,
                    config,
                    embedder,
                    vector_search,
                });
            }
        }

        let _lock = store::writer_lock(&path)?;
        let connection = if path.try_exists()? {
            let mut connection = store::connect(&path)?;
            vector_search.prepare(&connection)?;
            match store::stored_config(&connection)? {
                Some(stored) => {
                    check_config(&config, stored)?;
                    vector_search.check(&connection)?;
                }
                None => store::initialize(&mut connection, &config, vector_search)?,
            }
            connection
        } else {
            let (stage, connection) = Self::stage(&path, &config, vector_search)?;
            drop(connection);
            stage
                .persist_noclobber(&path)
                .map_err(|error| error.error)?;
            let connection = store::connect(&path)?;
            vector_search.prepare(&connection)?;
            connection
        };
        Ok(Self {
            path,
            connection,
            config,
            embedder,
            vector_search,
        })
    }

    /// Read the configuration of an existing index.
    pub fn read_config(path: &Path) -> Result<IndexConfig, EngineError> {
        let connection = store::connect(path)?;
        let snapshot = connection.unchecked_transaction()?;
        store::require_config(&snapshot)
    }

    /// Validate the complete source snapshot before reusing a benchmark index.
    pub fn validate_snapshot<'a>(
        &self,
        sources: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<IndexCounts, EngineError> {
        let snapshot = self.connection.unchecked_transaction()?;
        check_config(&self.config, store::require_config(&snapshot)?)?;
        let mut statement = snapshot.prepare("SELECT id, revision FROM sources ORDER BY id")?;
        let mut rows = statement.query([])?;
        for (id, revision) in sources {
            let Some(row) = rows.next()? else {
                return Err(EngineError::InvalidIndex(
                    "benchmark source snapshot differs",
                ));
            };
            if id != row.get::<_, String>(0)? || revision != row.get::<_, String>(1)? {
                return Err(EngineError::InvalidIndex(
                    "benchmark source snapshot differs",
                ));
            }
        }
        if rows.next()?.is_some() {
            return Err(EngineError::InvalidIndex(
                "benchmark source snapshot differs",
            ));
        }
        Ok(snapshot.query_row(
            "SELECT (SELECT count(*) FROM chunks), (SELECT count(*) FROM embeddings)",
            [],
            |row| {
                Ok(IndexCounts {
                    chunks: row.get(0)?,
                    vectors: row.get(1)?,
                })
            },
        )?)
    }

    /// Build a replacement separately and publish it only if the report has no issues.
    /// A completed stage survives a busy destination and is retried by the next rebuild.
    pub fn rebuild(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
        sources: impl IntoIterator<Item = SourceEvent>,
    ) -> Result<SyncReport, EngineError> {
        Self::rebuild_with_search(path, config, embedder, sources, VectorSearch::Rust)
    }

    pub fn rebuild_with_search(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
        sources: impl IntoIterator<Item = SourceEvent>,
        vector_search: VectorSearch,
    ) -> Result<SyncReport, EngineError> {
        Self::rebuild_with_progress(path, config, embedder, sources, vector_search, |_| {})
    }

    /// Report staged source counts. Publication still requires a successful rebuild.
    pub fn rebuild_with_progress(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
        sources: impl IntoIterator<Item = SourceEvent>,
        vector_search: VectorSearch,
        progress: impl FnMut(&SyncReport),
    ) -> Result<SyncReport, EngineError> {
        validate_config(&config)?;
        let path = store::index_path(path)?;
        let _lock = store::writer_lock(&path)?;
        if path.try_exists()? {
            let connection = store::connect(&path)?;
            vector_search.prepare(&connection)?;
            store::check_application(&connection)?;
            vector_search.check(&connection)?;
        }
        let stage_path = store::stage_path(&path);

        let completed = if stage_path.try_exists()? {
            // Retry publishing the previously completed stage; discard it if incompatible.
            let connection = store::connect(&stage_path)?;
            vector_search.prepare(&connection)?;
            if check_config(&config, store::require_config(&connection)?).is_ok()
                && vector_search.check(&connection).is_ok()
            {
                Some(connection)
            } else {
                drop(connection);
                fs::remove_file(&stage_path)?;
                None
            }
        } else {
            None
        };
        let (stage, connection, report) = if let Some(connection) = completed {
            (None, connection, None)
        } else {
            let (stage, connection) = Self::stage(&path, &config, vector_search)?;
            let mut engine = Self {
                path: stage.to_path_buf(),
                connection,
                config,
                embedder,
                vector_search,
            };
            let report = engine.sync_locked(sources, progress)?;
            if report.issue_count != 0 {
                return Ok(report);
            }
            (Some(stage), engine.connection, Some(report))
        };

        if path.try_exists()? {
            // SQLite publishes the replacement as one transaction, including for existing handles.
            let mut live = store::connect(&path)?;
            vector_search.prepare(&live)?;
            store::check_application(&live)?;
            store::check_journal_mode(&live)?;
            let published = {
                let backup = Backup::new(&connection, &mut live)?;
                matches!(backup.step(-1)?, StepResult::Done)
            };
            if !published {
                drop(connection);
                if let Some(stage) = stage {
                    stage.persist_noclobber(&stage_path).map_err(|e| e.error)?;
                }
                return Err(EngineError::PublishBusy);
            }
        } else {
            drop(connection);
            match stage {
                Some(stage) => stage.persist_noclobber(&path).map_err(|e| e.error)?,
                None => fs::rename(&stage_path, &path)?,
            }
        }
        if stage_path.try_exists()? {
            fs::remove_file(&stage_path)?;
        }
        Ok(report.unwrap_or_default())
    }

    fn stage(
        path: &Path,
        config: &IndexConfig,
        vector_search: VectorSearch,
    ) -> Result<(tempfile::TempPath, Connection), EngineError> {
        let stage = tempfile::Builder::new()
            .prefix(".nqt-stage-")
            .tempfile_in(path.parent().expect("index path has a parent"))?
            .into_temp_path();
        let mut connection = store::connect(&stage)?;
        vector_search.prepare(&connection)?;
        store::initialize(&mut connection, config, vector_search)?;
        Ok((stage, connection))
    }
}

pub struct IndexCounts {
    pub chunks: u64,
    pub vectors: u64,
}

fn validate_config(config: &IndexConfig) -> Result<(), EngineError> {
    if config.dimensions == 0 || config.dimensions.checked_mul(size_of::<f32>()).is_none() {
        return Err(EngineError::InvalidIndex("invalid embedding dimensions"));
    }
    Ok(())
}

fn check_config(requested: &IndexConfig, stored: IndexConfig) -> Result<(), EngineError> {
    if requested != &stored {
        return Err(EngineError::ConfigMismatch {
            requested: Box::new(requested.clone()),
            stored: Box::new(stored),
        });
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "index configuration mismatch; open with the stored configuration or rebuild\nstored: {stored:?}\nrequested: {requested:?}"
    )]
    ConfigMismatch {
        requested: Box<IndexConfig>,
        stored: Box<IndexConfig>,
    },
    #[error("invalid index: {0}")]
    InvalidIndex(&'static str),
    #[error("embedding: {0}")]
    Inference(String),
    #[error("could not publish rebuilt index: database is busy")]
    PublishBusy,
}

#[cfg(test)]
mod tests;
