mod embedding;
pub mod model;
mod query;
mod store;
mod sync;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use embedding::Embedder;
use nqt_core::{IndexConfig, SourceEvent, SyncReport};
pub use query::QueryTimings;
use rusqlite::Connection;
use rusqlite::backup::{Backup, StepResult};

pub struct Engine {
    path: PathBuf,
    connection: Connection,
    config: IndexConfig,
    embedder: Box<dyn Embedder>,
}

impl Engine {
    /// Open or create an index with the requested configuration.
    pub fn open(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
    ) -> Result<Self, EngineError> {
        validate_config(&config)?;
        let path = store::index_path(path)?;
        if path.try_exists()? {
            let connection = store::connect(&path)?;
            let stored = {
                let snapshot = connection.unchecked_transaction()?;
                store::stored_config(&snapshot)?
            };
            if let Some(stored) = stored {
                check_config(&config, stored)?;
                return Ok(Self {
                    path,
                    connection,
                    config,
                    embedder,
                });
            }
        }

        let _lock = store::writer_lock(&path)?;
        let connection = if path.try_exists()? {
            let mut connection = store::connect(&path)?;
            match store::stored_config(&connection)? {
                Some(stored) => check_config(&config, stored)?,
                None => store::initialize(&mut connection, &config)?,
            }
            connection
        } else {
            let (stage, connection) = Self::stage(&path, &config)?;
            drop(connection);
            stage
                .persist_noclobber(&path)
                .map_err(|error| error.error)?;
            store::connect(&path)?
        };
        Ok(Self {
            path,
            connection,
            config,
            embedder,
        })
    }

    /// Read the configuration of an existing index.
    pub fn read_config(path: &Path) -> Result<IndexConfig, EngineError> {
        let connection = store::connect(path)?;
        let snapshot = connection.unchecked_transaction()?;
        store::require_config(&snapshot)
    }

    /// Build a replacement separately and publish it only if the report has no issues.
    /// A completed stage survives a busy destination and is retried by the next rebuild.
    pub fn rebuild(
        path: &Path,
        config: IndexConfig,
        embedder: Box<dyn Embedder>,
        sources: impl IntoIterator<Item = SourceEvent>,
    ) -> Result<SyncReport, EngineError> {
        validate_config(&config)?;
        let path = store::index_path(path)?;
        let _lock = store::writer_lock(&path)?;
        if path.try_exists()? {
            store::check_application(&store::connect(&path)?)?;
        }
        let stage_path = store::stage_path(&path);

        let (stage, connection, report) = if stage_path.try_exists()? {
            // Retry publishing the previously completed stage; discard it if incompatible.
            let connection = store::connect(&stage_path)?;
            match check_config(&config, store::require_config(&connection)?) {
                Ok(()) => (None, connection, None),
                Err(_) => {
                    drop(connection);
                    fs::remove_file(&stage_path)?;
                    return Self::rebuild(path.as_path(), config, embedder, sources);
                }
            }
        } else {
            let (stage, connection) = Self::stage(&path, &config)?;
            let mut engine = Self {
                path: stage.to_path_buf(),
                connection,
                config,
                embedder,
            };
            let report = engine.sync_locked(sources)?;
            if report.issue_count != 0 {
                return Ok(report);
            }
            (Some(stage), engine.connection, Some(report))
        };

        if path.try_exists()? {
            // SQLite publishes the replacement as one transaction, including for existing handles.
            let mut live = store::connect(&path)?;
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
    ) -> Result<(tempfile::TempPath, Connection), EngineError> {
        let stage = tempfile::Builder::new()
            .prefix(".nqt-stage-")
            .tempfile_in(path.parent().expect("index path has a parent"))?
            .into_temp_path();
        let mut connection = store::connect(&stage)?;
        store::initialize(&mut connection, config)?;
        Ok((stage, connection))
    }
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
