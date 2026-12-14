use std::ffi::{CStr, c_char};
use std::ptr;

use rusqlite::{Connection, ffi, params};
use sqlite_vec as _;

use super::{Neighbor, scan, vector_bytes};
use crate::EngineError;

// The crate exposes a placeholder signature; declare the SQLite entry point
// with its real ABI and register on this connection only.
unsafe extern "C" {
    fn sqlite3_vec_init(
        db: *mut ffi::sqlite3,
        error: *mut *mut c_char,
        api: *const ffi::sqlite3_api_routines,
    ) -> std::ffi::c_int;
}

pub(super) fn register(connection: &Connection) -> Result<(), EngineError> {
    if cfg!(target_endian = "big") {
        return Err(EngineError::InvalidIndex(
            "sqlite-vec requires little-endian vectors",
        ));
    }
    // sqlite-vec is built with SQLITE_CORE and uses the bundled SQLite symbols.
    let mut error = ptr::null_mut();
    let code = unsafe { sqlite3_vec_init(connection.handle(), &mut error, ptr::null()) };
    let message = if error.is_null() {
        None
    } else {
        // The extension allocates its error string with SQLite's allocator.
        let message = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        unsafe { ffi::sqlite3_free(error.cast()) };
        Some(message)
    };
    if code != ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(
            ffi::Error::new(code),
            message.or_else(|| Some("could not initialize sqlite-vec".into())),
        )
        .into());
    }
    Ok(())
}

pub(super) fn initialize(connection: &Connection, dimensions: usize) -> Result<(), EngineError> {
    connection.execute_batch(&format!(
        "CREATE VIRTUAL TABLE vector_index USING vec0(vector float[{dimensions}] distance_metric=cosine);
         CREATE TRIGGER vector_insert AFTER INSERT ON embeddings BEGIN
             INSERT INTO vector_index(rowid, vector) VALUES (new.id, new.vector);
         END;
         CREATE TRIGGER vector_delete AFTER DELETE ON embeddings BEGIN
             DELETE FROM vector_index WHERE rowid = old.id;
         END;"
    ))?;
    Ok(())
}

pub(super) fn neighbors(
    connection: &Connection,
    query: &nqt_core::Query,
    embedding: &[f32],
    limit: usize,
    min_score: f64,
) -> Result<Vec<Neighbor>, EngineError> {
    const MAX_K: usize = 4096;
    // vec0 cannot filter on exact passage eligibility or collapse multiple
    // embeddings per passage. Use the same scalar distance in a filtered scan.
    if !query.require.is_empty() || !query.exclude.is_empty() || limit >= MAX_K {
        return scan(connection, query, embedding, limit, min_score, true);
    }

    let bytes = vector_bytes(embedding);
    let mut k = (limit + 1).next_power_of_two();
    let mut statement = connection.prepare(
        "WITH nearest AS MATERIALIZED (
             SELECT rowid AS embedding_id, distance FROM vector_index
             WHERE vector MATCH ?1 AND k = ?2 ORDER BY distance
         ), bounds AS MATERIALIZED (
             SELECT count(*) AS found, max(distance) AS last_distance FROM nearest
         ), ranked AS MATERIALIZED (
             SELECT chunks.passage_id, min(nearest.distance) AS distance
             FROM nearest CROSS JOIN chunks INDEXED BY chunk_embedding USING (embedding_id)
             GROUP BY chunks.passage_id
             ORDER BY distance, chunks.passage_id LIMIT ?3
         )
         SELECT passage_id, 1.0 - distance, found, 1.0 - last_distance
         FROM bounds LEFT JOIN ranked ON true ORDER BY distance, passage_id",
    )?;
    loop {
        let mut rows = statement.query(params![bytes, k, limit])?;
        let mut result = Vec::new();
        let row = rows.next()?.expect("bounds always returns one row");
        let found: usize = row.get(2)?;
        let boundary = row.get::<_, Option<f64>>(3)?.unwrap_or(f64::NEG_INFINITY);
        let mut row = Some(row);
        while let Some(current) = row {
            if let Some(score) = current.get::<_, Option<f64>>(1)?
                && score >= min_score
            {
                result.push(Neighbor {
                    id: current.get(0)?,
                    score,
                });
            }
            row = rows.next()?;
        }
        // An unseen embedding can still change membership if it ties at the cutoff.
        if found < k
            || boundary < min_score
            || (result.len() == limit && result.last().is_some_and(|last| last.score > boundary))
        {
            return Ok(result);
        }
        if k == MAX_K {
            return scan(connection, query, embedding, limit, min_score, true);
        }
        k *= 2;
    }
}
