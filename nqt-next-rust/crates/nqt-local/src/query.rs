use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::io;
use std::time::Instant;

use nqt_core::{Location, Query, SearchResult, eligible, fuse, lexical_terms};
use rusqlite::{Connection, OptionalExtension};

use crate::sync::elapsed_ms;
use crate::{Engine, EngineError, check_config, store, vector};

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
pub fn min_cosine() -> Result<f64, EngineError> {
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

pub fn parse_min_cosine(raw: &str) -> Result<f64, String> {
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
pub const MIN_CANDIDATES: usize = 50;

pub struct Candidate {
    pub score: Option<f64>,
    pub locations: Vec<Location>,
}

#[derive(Default)]
pub struct QueryDiagnostics {
    pub semantic_neighbors: Vec<Candidate>,
    pub semantic_admitted: usize,
    pub lexical_before_admission: Vec<Candidate>,
    pub lexical_candidates: Vec<Candidate>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct QueryTimings {
    /// Model initialization incurred by this query. Included in `embedding_ms`.
    pub model_initialization_ms: u64,
    pub embedding_ms: u64,
    pub semantic_ms: u64,
    pub lexical_ms: u64,
    pub ranking_ms: u64,
    pub semantic_precise_ms: f64,
    pub diagnostics_ms: f64,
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
        self.search(query, min_cosine()?, None)
    }

    /// Run with a frozen gate. Optional diagnostics are collected after timing.
    pub fn query_experiment(
        &mut self,
        query: &Query,
        min_cosine: f64,
        diagnostics: Option<&mut QueryDiagnostics>,
    ) -> Result<(Vec<SearchResult>, QueryTimings), EngineError> {
        if !(0.0..=1.0).contains(&min_cosine) {
            return Err(invalid_override(
                "expected a cosine threshold in 0..=1".into(),
            ));
        }
        self.search(query, min_cosine, diagnostics)
    }

    fn search(
        &mut self,
        query: &Query,
        min_cosine: f64,
        diagnostics: Option<&mut QueryDiagnostics>,
    ) -> Result<(Vec<SearchResult>, QueryTimings), EngineError> {
        {
            let snapshot = self.connection.unchecked_transaction()?;
            check_config(&self.config, store::require_config(&snapshot)?)?;
        }
        let initialization_ms = self.embedder.model_initialization_ms();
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
            if let Some(diagnostics) = diagnostics {
                *diagnostics = QueryDiagnostics::default();
            }
            return Ok((Vec::new(), timings));
        }
        let limit = query.limit.max(MIN_CANDIDATES);

        let started = Instant::now();
        let min_score = if diagnostics.is_some() {
            f64::NEG_INFINITY
        } else {
            min_cosine
        };
        let neighbors = vector::neighbors(
            self.vector_search,
            &transaction,
            query,
            &embedding,
            limit,
            min_score,
        )?;
        let semantic: HashMap<_, _> = neighbors
            .iter()
            .take_while(|neighbor| neighbor.score >= min_cosine)
            .enumerate()
            .map(|(index, neighbor)| (neighbor.id, index + 1))
            .collect();
        let semantic_elapsed = started.elapsed();
        timings.semantic_ms = semantic_elapsed.as_millis() as u64;
        timings.semantic_precise_ms = semantic_elapsed.as_secs_f64() * 1_000.0;

        let started = Instant::now();
        let mut lexical_before_admission = diagnostics.is_some().then(Vec::new);
        let lexical = lexical_ranks(
            &transaction,
            query,
            &semantic,
            limit,
            lexical_before_admission.as_mut(),
        )?;
        timings.lexical_ms = elapsed_ms(started);

        let started = Instant::now();
        let results = ranked_results(&transaction, &semantic, &lexical, query.limit)?;
        if let Some(diagnostics) = diagnostics {
            let started = Instant::now();
            let mut locations = transaction.prepare(LOCATIONS_SQL)?;
            let mut lexical_order: Vec<_> = lexical.into_iter().collect();
            lexical_order.sort_unstable_by_key(|&(_, rank)| rank);
            *diagnostics = QueryDiagnostics {
                semantic_neighbors: neighbors
                    .into_iter()
                    .map(|neighbor| candidate(&mut locations, neighbor.id, Some(neighbor.score)))
                    .collect::<Result<_, _>>()?,
                semantic_admitted: semantic.len(),
                lexical_before_admission: lexical_before_admission
                    .unwrap_or_default()
                    .into_iter()
                    .map(|id| candidate(&mut locations, id, None))
                    .collect::<Result<_, _>>()?,
                lexical_candidates: lexical_order
                    .into_iter()
                    .map(|(id, _)| candidate(&mut locations, id, None))
                    .collect::<Result<_, _>>()?,
            };
            timings.diagnostics_ms = started.elapsed().as_secs_f64() * 1_000.0;
        }
        transaction.commit()?;
        timings.ranking_ms =
            (started.elapsed().as_secs_f64() * 1_000.0 - timings.diagnostics_ms) as u64;
        Ok((results, timings))
    }
}

fn lexical_ranks(
    connection: &Connection,
    query: &Query,
    semantic: &HashMap<i64, usize>,
    limit: usize,
    mut before_admission: Option<&mut Vec<i64>>,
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
        if let Some(before) = before_admission.as_deref_mut()
            && before.len() < limit
        {
            before.push(id);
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
    semantic: &HashMap<i64, usize>,
    lexical: &HashMap<i64, usize>,
    limit: usize,
) -> Result<Vec<SearchResult>, EngineError> {
    let mut ranked = Vec::new();
    for (&id, &rank) in semantic {
        let lexical_rank = lexical.get(&id).copied();
        ranked.push((
            id,
            fuse(Some(rank), lexical_rank),
            lexical_rank.unwrap_or(usize::MAX),
        ));
    }
    ranked.extend(
        lexical
            .iter()
            .filter(|(id, _)| !semantic.contains_key(id))
            .map(|(&id, &rank)| (id, fuse(None, Some(rank)), rank)),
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
    let mut locations = connection.prepare(LOCATIONS_SQL)?;
    let mut results = Vec::new();
    for (id, score, _) in ranked.into_iter().take(limit) {
        results.push(SearchResult {
            text: text.query_row([id], |row| row.get(0))?,
            locations: candidate(&mut locations, id, None)?.locations,
            score,
        });
    }
    Ok(results)
}

const LOCATIONS_SQL: &str = "SELECT chunks.source_id, sources.revision, chunks.start, chunks.end
    FROM chunks JOIN sources ON sources.id = chunks.source_id
    WHERE chunks.passage_id = ? ORDER BY chunks.source_id, chunks.start, chunks.end";

fn candidate(
    locations: &mut rusqlite::Statement<'_>,
    id: i64,
    score: Option<f64>,
) -> Result<Candidate, EngineError> {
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
    Ok(Candidate { score, locations })
}

#[cfg(test)]
mod tests {
    use super::*;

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
