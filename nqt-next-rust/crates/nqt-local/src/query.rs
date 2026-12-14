use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::io;
use std::time::Instant;

use nqt_core::{Location, Query, SearchResult, eligible, fuse, lexical_terms};
use rusqlite::{Connection, OptionalExtension};

use crate::sync::elapsed_ms;
use crate::{Engine, EngineError, check_config, store};

// Semantic relevance gate; calibrated on datasets/public-wiki in M2
// (docs/m2-calibration.md). The 0.84 candidate won the pre-declared held-out
// A/B but regressed the M1 regression fixture (7/20 false abstentions,
// including the flagship hosting query), so M1's 0.81 stays the default
// pending M3 work on per-corpus calibration.
pub const DEFAULT_MIN_COSINE: f64 = 0.81;
// Calibration override, read per query so a sweep needs no rebuild.
const MIN_COSINE_ENV: &str = "NQT_MIN_COSINE";

/// The gate threshold for one query: `NQT_MIN_COSINE` when set, else the
/// frozen default. Invalid values fail the query loudly instead of silently
/// falling back, so a mis-typed sweep point cannot masquerade as a result.
fn min_cosine() -> Result<f64, EngineError> {
    match std::env::var(MIN_COSINE_ENV) {
        Ok(raw) => parse_min_cosine(&raw).map_err(invalid_override),
        Err(env::VarError::NotPresent) => Ok(DEFAULT_MIN_COSINE),
        Err(env::VarError::NotUnicode(value)) => Err(invalid_override(format!(
            "{MIN_COSINE_ENV} is not valid Unicode: {value:?}"
        ))),
    }
}

fn invalid_override(reason: String) -> EngineError {
    EngineError::Io(io::Error::new(io::ErrorKind::InvalidData, reason))
}

fn parse_min_cosine(raw: &str) -> Result<f64, String> {
    let value = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("{MIN_COSINE_ENV} {raw:?} does not parse as a number"))?;
    if !(0.0..=1.0).contains(&value) {
        return Err(format!("{MIN_COSINE_ENV} {raw:?} is outside 0.0..=1.0"));
    }
    Ok(value)
}

// Candidate pool size so filters cannot starve the requested limit.
const MIN_CANDIDATES: usize = 50;

#[derive(Clone, Copy, Debug, Default)]
pub struct QueryTimings {
    /// Model initialization incurred by this query. Included in `embedding_ms`.
    pub model_initialization_ms: u64,
    pub embedding_ms: u64,
    pub semantic_ms: u64,
    pub lexical_ms: u64,
    pub ranking_ms: u64,
}

impl Engine {
    /// Search the last committed index without discovering sources.
    pub fn query(&mut self, query: &Query) -> Result<Vec<SearchResult>, EngineError> {
        self.query_timed(query).map(|(results, _)| results)
    }

    pub fn query_timed(
        &mut self,
        query: &Query,
    ) -> Result<(Vec<SearchResult>, QueryTimings), EngineError> {
        {
            let snapshot = self.connection.unchecked_transaction()?;
            check_config(&self.config, store::require_config(&snapshot)?)?;
        }
        let initialization_ms = self.embedder.model_initialization_ms();
        let min_cosine = min_cosine()?;
        let started = Instant::now();
        let embedding = self
            .embedder
            .embed_query(&query.text)
            .and_then(|vector| store::normalized(vector, self.config.dimensions))
            .map_err(EngineError::Inference)?;
        let embedding_ms = elapsed_ms(started);

        let transaction = self.connection.transaction()?;
        check_config(&self.config, store::require_config(&transaction)?)?;
        let mut timings = QueryTimings {
            model_initialization_ms: self
                .embedder
                .model_initialization_ms()
                .saturating_sub(initialization_ms),
            embedding_ms,
            ..QueryTimings::default()
        };
        if query.limit == 0 {
            return Ok((Vec::new(), timings));
        }
        let limit = query.limit.max(MIN_CANDIDATES);

        let started = Instant::now();
        let semantic = semantic_ranks(&transaction, query, &embedding, limit, min_cosine)?;
        timings.semantic_ms = elapsed_ms(started);

        let started = Instant::now();
        let lexical = lexical_ranks(&transaction, query, &semantic, limit)?;
        timings.lexical_ms = elapsed_ms(started);

        let started = Instant::now();
        let results = ranked_results(&transaction, semantic, lexical, query.limit)?;
        transaction.commit()?;
        timings.ranking_ms = elapsed_ms(started);
        Ok((results, timings))
    }
}

fn semantic_ranks(
    connection: &Connection,
    query: &Query,
    embedding: &[f32],
    limit: usize,
    min_cosine: f64,
) -> Result<HashMap<i64, usize>, EngineError> {
    let mut statement = connection.prepare(
        "SELECT chunks.passage_id, passages.text, embeddings.vector
         FROM chunks INDEXED BY chunk_passage
         CROSS JOIN passages ON passages.id = chunks.passage_id
         CROSS JOIN embeddings ON embeddings.id = chunks.embedding_id
         GROUP BY chunks.passage_id, chunks.embedding_id
         ORDER BY chunks.passage_id, chunks.embedding_id",
    )?;
    let mut rows = statement.query([])?;
    let mut best = BTreeSet::new();
    let mut current = None;
    while let Some(row) = rows.next()? {
        let id = row.get::<_, i64>(0)?;
        if current
            .as_ref()
            .is_none_or(|(passage, _, _)| id != *passage)
        {
            add_neighbor(&mut best, current, limit, min_cosine);
            let text = row.get::<_, String>(1)?;
            current = Some((id, eligible(&text, query), f64::NEG_INFINITY));
        }
        if let Some((_, true, similarity)) = current.as_mut() {
            let value = row.get_ref(2)?;
            let bytes = value
                .as_blob()
                .map_err(|_| EngineError::InvalidIndex("embedding is not binary"))?;
            *similarity = similarity.max(dot(bytes, embedding)?);
        }
    }
    add_neighbor(&mut best, current, limit, min_cosine);
    Ok(best
        .into_iter()
        .rev()
        .enumerate()
        .map(|(index, (_, Reverse(id)))| (id, index + 1))
        .collect())
}

fn dot(bytes: &[u8], query: &[f32]) -> Result<f64, EngineError> {
    if bytes.len() != std::mem::size_of_val(query) {
        return Err(EngineError::InvalidIndex("incorrect embedding size"));
    }
    let score = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .zip(query)
        .map(|(&bytes, &query)| f64::from(f32::from_le_bytes(bytes)) * f64::from(query))
        .sum::<f64>();
    if !score.is_finite() {
        return Err(EngineError::InvalidIndex("non-finite stored embedding"));
    }
    Ok(score)
}

fn add_neighbor(
    best: &mut BTreeSet<(u64, Reverse<i64>)>,
    candidate: Option<(i64, bool, f64)>,
    limit: usize,
    min_cosine: f64,
) {
    if let Some((id, true, similarity)) = candidate
        && similarity >= min_cosine
    {
        // Positive IEEE floats sort numerically by their bits; fold -0.0
        // onto +0.0 so its sign bit cannot sort above every positive score.
        let similarity = if similarity == 0.0 { 0.0 } else { similarity };
        best.insert((similarity.to_bits(), Reverse(id)));
        if best.len() > limit {
            best.pop_first();
        }
    }
}

fn lexical_ranks(
    connection: &Connection,
    query: &Query,
    semantic: &HashMap<i64, usize>,
    limit: usize,
) -> Result<HashMap<i64, usize>, EngineError> {
    let query_terms = lexical_terms(&query.text);
    let terms = query_terms
        .iter()
        .cloned()
        .chain(query.hints.iter().flat_map(|hint| lexical_terms(hint)))
        .collect::<BTreeSet<_>>();
    if terms.is_empty() {
        return Ok(HashMap::new());
    }
    let expression = terms
        .iter()
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ");
    let query_terms: HashSet<_> = query_terms.iter().map(String::as_str).collect();
    let rare_terms = rare_terms(connection, &query_terms)?;
    let mut statement = connection
        .prepare("SELECT rowid FROM lexical WHERE lexical MATCH ? ORDER BY rank, rowid")?;
    let mut rows = statement.query([expression])?;
    let mut passage = connection.prepare(
        "SELECT passages.text, lexical.terms FROM passages
         JOIN lexical ON lexical.rowid = passages.id WHERE passages.id = ?",
    )?;
    let mut ranks = HashMap::new();
    while ranks.len() < limit
        && let Some(row) = rows.next()?
    {
        let id = row.get::<_, i64>(0)?;
        let (text, terms): (String, String) =
            passage.query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if !eligible(&text, query) {
            continue;
        }
        if semantic.contains_key(&id) || lexical_evidence(&terms, &query_terms, &rare_terms) {
            ranks.insert(id, ranks.len() + 1);
        }
    }
    Ok(ranks)
}

fn rare_terms<'a>(
    connection: &Connection,
    query_terms: &HashSet<&'a str>,
) -> Result<HashSet<&'a str>, EngineError> {
    let mut lookup = connection.prepare("SELECT doc FROM lexical_vocabulary WHERE term = ?")?;
    let mut rare = HashSet::new();
    for &term in query_terms {
        let identifier =
            term.chars().any(char::is_numeric) && term.chars().any(char::is_alphabetic);
        if (identifier || term.chars().count() >= 8)
            && lookup
                .query_row([term], |row| row.get::<_, u64>(0))
                .optional()?
                == Some(1)
        {
            rare.insert(term);
        }
    }
    Ok(rare)
}

fn lexical_evidence(terms: &str, query: &HashSet<&str>, rare: &HashSet<&str>) -> bool {
    let mut hits = terms.split(' ').filter(|term| query.contains(term));
    let Some(first) = hits.next() else {
        return false;
    };
    query.len() == 1 || rare.contains(first) || hits.any(|term| term != first)
}

fn ranked_results(
    connection: &Connection,
    semantic: HashMap<i64, usize>,
    mut lexical: HashMap<i64, usize>,
    limit: usize,
) -> Result<Vec<SearchResult>, EngineError> {
    let mut ranked = Vec::new();
    for (id, rank) in semantic {
        let lexical_rank = lexical.remove(&id);
        ranked.push((
            id,
            fuse(Some(rank), lexical_rank),
            lexical_rank.unwrap_or(usize::MAX),
        ));
    }
    ranked.extend(
        lexical
            .into_iter()
            .map(|(id, rank)| (id, fuse(None, Some(rank)), rank)),
    );
    // Let exact lexical evidence break equal fusion scores.
    ranked.sort_unstable_by(
        |(left_id, left, left_lexical), (right_id, right, right_lexical)| {
            right
                .total_cmp(left)
                .then_with(|| left_lexical.cmp(right_lexical))
                .then_with(|| left_id.cmp(right_id))
        },
    );

    let mut text = connection.prepare("SELECT text FROM passages WHERE id = ?")?;
    let mut locations = connection.prepare(
        "SELECT chunks.source_id, sources.revision, chunks.start, chunks.end
         FROM chunks JOIN sources ON sources.id = chunks.source_id
         WHERE chunks.passage_id = ? ORDER BY chunks.source_id, chunks.start, chunks.end",
    )?;
    let mut results = Vec::new();
    for (id, score, _) in ranked.into_iter().take(limit) {
        let locations = locations
            .query_map([id], |row| {
                Ok(Location {
                    source_id: row.get(0)?,
                    revision: row.get(1)?,
                    start: row.get(2)?,
                    end: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        results.push(SearchResult {
            text: text.query_row([id], |row| row.get(0))?,
            locations,
            score,
        });
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_zero_does_not_sort_above_positive_scores() {
        // -0.0 passes a >= 0.0 gate; its bits would otherwise order it as
        // the best candidate of all.
        let mut best = BTreeSet::new();
        add_neighbor(&mut best, Some((1, true, 0.5)), 5, 0.0);
        add_neighbor(&mut best, Some((2, true, -0.0)), 5, 0.0);
        add_neighbor(&mut best, Some((3, true, 0.25)), 5, 0.0);
        let best_to_worst: Vec<i64> = best.into_iter().rev().map(|(_, Reverse(id))| id).collect();
        assert_eq!(best_to_worst, [1, 3, 2]);
    }

    #[test]
    fn default_gate_stays_at_the_m1_value_until_m2_freezes_a_change() {
        assert_eq!(DEFAULT_MIN_COSINE, 0.81);
    }

    #[test]
    fn unset_override_keeps_the_default() {
        if std::env::var_os(MIN_COSINE_ENV).is_some() {
            eprintln!("skipped: {MIN_COSINE_ENV} is set for this process");
            return;
        }
        assert_eq!(min_cosine().unwrap(), DEFAULT_MIN_COSINE);
    }

    #[test]
    fn override_parses_trimmed_numbers_within_the_cosine_range() {
        for (raw, expected) in [("0.7", 0.7), (" 0.85 ", 0.85), ("0", 0.0), ("1", 1.0)] {
            assert_eq!(parse_min_cosine(raw).unwrap(), expected, "{raw:?}");
        }
    }

    #[test]
    fn override_rejects_values_it_cannot_trust() {
        for raw in ["", "   ", "abc", "0.5x", "-0.01", "1.01", "NaN", "inf"] {
            let reason = parse_min_cosine(raw).unwrap_err();
            assert!(reason.contains(MIN_COSINE_ENV), "{raw:?}: {reason}");
        }
    }

    #[test]
    fn invalid_override_is_a_loud_error_not_a_fallback() {
        // The env value itself is process state; the parser carries the rule.
        let reason = parse_min_cosine("0.9c").unwrap_err();
        assert!(reason.contains("does not parse"), "{reason}");
        let reason = parse_min_cosine("2.0").unwrap_err();
        assert!(reason.contains("outside 0.0..=1.0"), "{reason}");
    }
}
