use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use nqt_core::{Location, Query, SearchResult, Source, source_revision};
use serde::Deserialize;

macro_rules! corpus {
    ($($name:literal),+ $(,)?) => {
        [$(($name, include_str!(concat!("../fixtures/corpus/", $name)))),+]
    };
}

const SOURCES: &[(&str, &str)] = &corpus![
    "archive-current.md",
    "archive-legacy.txt",
    "bike.md",
    "field-note.md",
    "keys-copy.txt",
    "keys.txt",
    "library.md",
    "queue-incident.md",
    "release.md",
    "supplier.md",
    "team-journal.md",
    "venue.md",
    "woodshop.md",
];
const CASES: &str = include_str!("../fixtures/cases.json");

pub struct FixtureSource {
    pub source: Source,
    revision: String,
}

pub struct Case {
    pub id: String,
    pub slice: String,
    pub query: Query,
    pub judgments: Vec<Location>,
}

#[derive(Deserialize)]
struct RawCase {
    id: String,
    slice: String,
    query: Query,
    relevant: Vec<(String, String)>,
}

pub fn sources() -> BTreeMap<String, FixtureSource> {
    SOURCES
        .iter()
        .map(|&(id, text)| {
            let source = Source {
                id: id.into(),
                text: text.into(),
            };
            let revision = source_revision(text);
            (id.into(), FixtureSource { source, revision })
        })
        .collect()
}

pub fn cases(sources: &BTreeMap<String, FixtureSource>) -> Result<Vec<Case>> {
    let raw: Vec<RawCase> = serde_json::from_str(CASES).context("invalid fixture cases")?;
    let mut ids = BTreeSet::new();
    raw.into_iter()
        .map(|raw| {
            ensure!(ids.insert(raw.id.clone()), "duplicate case id {}", raw.id);
            let judgments = raw
                .relevant
                .into_iter()
                .map(|(id, quote)| {
                    let source = sources
                        .get(&id)
                        .with_context(|| format!("unknown source {id}"))?;
                    ensure!(!quote.is_empty(), "empty judgment in {id}");
                    let mut matches = source.source.text.match_indices(&quote);
                    let (start, _) = matches
                        .next()
                        .with_context(|| format!("missing quote in {id}: {quote}"))?;
                    ensure!(matches.next().is_none(), "ambiguous quote in {id}: {quote}");
                    Ok(Location {
                        source_id: id,
                        revision: source.revision.clone(),
                        start,
                        end: start + quote.len(),
                    })
                })
                .collect::<Result<Vec<_>>>()
                .with_context(|| format!("case {}", raw.id))?;
            Ok(Case {
                id: raw.id,
                slice: raw.slice,
                query: raw.query,
                judgments,
            })
        })
        .collect()
}

pub fn validate_results(
    results: &[SearchResult],
    sources: &BTreeMap<String, FixtureSource>,
) -> Result<()> {
    for result in results {
        ensure!(
            !result.locations.is_empty(),
            "result has no source locations"
        );
        for location in &result.locations {
            let source = sources
                .get(&location.source_id)
                .with_context(|| format!("unexpected source {}", location.source_id))?;
            ensure!(
                location.revision == source.revision
                    && source.source.text.get(location.start..location.end)
                        == Some(result.text.as_str()),
                "mismatched result location: {}:{}..{}",
                location.source_id,
                location.start,
                location.end
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixture_judgment_resolves_to_its_original_source() {
        let sources = sources();
        let cases = cases(&sources).unwrap();
        assert!((20..=30).contains(&cases.len()));
        assert!(cases.iter().any(|case| case.judgments.is_empty()));
        assert!(cases.iter().any(|case| case.judgments.len() > 1));
    }
}
