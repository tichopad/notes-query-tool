use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nqt_core::IndexConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::{EngineError, VectorSearch};

const SCHEMA_VERSION: u32 = 1;
const APPLICATION_ID: u32 = 0x4e51_5400;

pub(crate) fn index_path(path: &Path) -> Result<PathBuf, EngineError> {
    if path.try_exists()? {
        return Ok(path.canonicalize()?);
    }

    let filename = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected an index filename"))?;
    let parent = path.parent().expect("path with a filename has a parent");
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    fs::create_dir_all(parent)?;
    Ok(parent.canonicalize()?.join(filename))
}

pub(crate) fn stage_path(path: &Path) -> PathBuf {
    let mut filename = path.as_os_str().to_os_string();
    filename.push(".stage");
    PathBuf::from(filename)
}

pub(crate) fn writer_lock(path: &Path) -> Result<File, EngineError> {
    let mut filename = path.as_os_str().to_os_string();
    filename.push(".lock");
    // Keep the lockfile so every waiter continues to lock the same file.
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(filename)?;
    file.lock()?;
    Ok(file)
}

pub(crate) fn connect(path: &Path) -> Result<Connection, EngineError> {
    // Opening without CREATE also allows SQLite to recover a hot rollback journal.
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    connection.busy_timeout(Duration::from_secs(10))?;
    connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA temp_store = FILE;")?;
    Ok(connection)
}

pub(crate) fn check_journal_mode(connection: &Connection) -> Result<(), EngineError> {
    let mode: String = connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if mode != "delete" {
        return Err(EngineError::InvalidIndex(
            "expected SQLite DELETE journal mode",
        ));
    }
    Ok(())
}

pub(crate) fn check_application(connection: &Connection) -> Result<(), EngineError> {
    let application: u32 =
        connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    if application != APPLICATION_ID {
        return Err(EngineError::InvalidIndex("database does not belong to nqt"));
    }
    Ok(())
}

pub(crate) fn stored_config(connection: &Connection) -> Result<Option<IndexConfig>, EngineError> {
    let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let application: u32 =
        connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    if version == 0 && application == 0 {
        return Ok(None);
    }
    if application != APPLICATION_ID {
        return Err(EngineError::InvalidIndex("database does not belong to nqt"));
    }
    if version != SCHEMA_VERSION {
        return Err(EngineError::InvalidIndex(
            "unsupported SQLite schema version; rebuild the index",
        ));
    }
    let value: String =
        connection.query_row("SELECT config FROM metadata", [], |row| row.get(0))?;
    let config = serde_json::from_str(&value)
        .map_err(|_| EngineError::InvalidIndex("could not read index configuration"))?;
    Ok(Some(config))
}

pub(crate) fn require_config(connection: &Connection) -> Result<IndexConfig, EngineError> {
    stored_config(connection)?.ok_or(EngineError::InvalidIndex("missing index configuration"))
}

pub(crate) fn initialize(
    connection: &mut Connection,
    config: &IndexConfig,
    vector_search: VectorSearch,
) -> Result<(), EngineError> {
    check_journal_mode(connection)?;
    let transaction = connection.transaction()?;
    let has_tables = transaction
        .query_row("SELECT 1 FROM sqlite_schema LIMIT 1", [], |_| Ok(()))
        .optional()?
        .is_some();
    if has_tables {
        return Err(EngineError::InvalidIndex(
            "database contains unrecognized tables",
        ));
    }
    transaction.execute_batch(
        "
        CREATE TABLE metadata (config TEXT NOT NULL);
        CREATE TABLE sources (id TEXT PRIMARY KEY, revision TEXT NOT NULL) WITHOUT ROWID;
        CREATE INDEX source_revision ON sources (revision);
        CREATE TABLE embeddings (
            id INTEGER PRIMARY KEY,
            input TEXT NOT NULL UNIQUE,
            vector BLOB NOT NULL
        );
        CREATE TABLE passages (
            id INTEGER PRIMARY KEY,
            text TEXT NOT NULL UNIQUE
        );
        CREATE TABLE chunks (
            source_id TEXT NOT NULL REFERENCES sources (id) ON DELETE CASCADE,
            start INTEGER NOT NULL,
            end INTEGER NOT NULL,
            passage_id INTEGER NOT NULL REFERENCES passages (id),
            embedding_id INTEGER NOT NULL REFERENCES embeddings (id),
            PRIMARY KEY (source_id, start, end)
        ) WITHOUT ROWID;
        CREATE INDEX chunk_passage ON chunks (passage_id, embedding_id);
        CREATE INDEX chunk_embedding ON chunks (embedding_id);
        CREATE VIRTUAL TABLE lexical USING fts5(terms, tokenize='unicode61 remove_diacritics 0');
        CREATE VIRTUAL TABLE lexical_vocabulary USING fts5vocab(lexical, row);
        CREATE TRIGGER remove_unused_passage AFTER DELETE ON chunks
        WHEN NOT EXISTS (SELECT 1 FROM chunks WHERE passage_id = old.passage_id)
        BEGIN
            DELETE FROM lexical WHERE rowid = old.passage_id;
            DELETE FROM passages WHERE id = old.passage_id;
        END;
        ",
    )?;
    vector_search.initialize(&transaction, config.dimensions)?;
    let json = serde_json::to_string(config)
        .map_err(|_| EngineError::InvalidIndex("could not encode index configuration"))?;
    transaction.execute("INSERT INTO metadata (config) VALUES (?)", [json])?;
    transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
    transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    transaction.commit()?;
    Ok(())
}

pub(crate) fn normalized(vector: Vec<f32>, dimensions: usize) -> Result<Vec<f32>, String> {
    if vector.len() != dimensions {
        return Err(format!(
            "expected {dimensions} embedding dimensions, got {}",
            vector.len()
        ));
    }
    let norm = vector
        .iter()
        .map(|&value| f64::from(value).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Err("embedding must have a finite, nonzero norm".into());
    }
    Ok(vector
        .into_iter()
        .map(|value| (f64::from(value) / norm) as f32)
        .collect())
}
