use std::collections::{BTreeMap, BTreeSet, HashMap};

use nqt_core::{
    Query, SearchResult, dataset::DatasetSource, eligible, lexical_terms, sentence_excerpt,
};
use nqt_local::{Engine, EngineError, ExperimentOptions, QueryDiagnostics, QueryTimings};

pub fn query(
    engine: &mut Engine,
    query: &Query,
    options: ExperimentOptions,
    diagnostics: Option<&mut QueryDiagnostics>,
    sentences: bool,
    sources: &BTreeMap<String, DatasetSource>,
) -> Result<(Vec<SearchResult>, QueryTimings), EngineError> {
    if !sentences {
        return engine.query_experiment_with(query, options, diagnostics);
    }
    let parents = Query {
        require: Vec::new(),
        exclude: Vec::new(),
        ..query.clone()
    };
    let (results, timings) = engine.query_experiment_with(&parents, options, diagnostics)?;
    let excerpts = extract(results, query, |id| sources[id].source.text.len());
    Ok((excerpts, timings))
}

fn extract(
    parents: Vec<SearchResult>,
    query: &Query,
    source_len: impl Fn(&str) -> usize,
) -> Vec<SearchResult> {
    let terms = std::iter::once(&query.text)
        .chain(&query.hints)
        .flat_map(|text| lexical_terms(text))
        .collect::<BTreeSet<_>>();
    let mut ranks = HashMap::<String, usize>::new();
    let mut excerpts: Vec<SearchResult> = Vec::new();
    for parent in parents {
        let whole = parent
            .locations
            .iter()
            .any(|location| location.start == 0 && location.end == source_len(&location.source_id));
        let range = if whole {
            eligible(&parent.text, query).then_some(0..parent.text.len())
        } else {
            sentence_excerpt(&parent.text, query, &terms)
        };
        let Some(range) = range else { continue };
        let text = &parent.text[range.clone()];
        let locations = parent.locations.into_iter().map(|mut location| {
            location.end = location.start + range.end;
            location.start += range.start;
            location
        });
        if let Some(&rank) = ranks.get(text) {
            excerpts[rank].locations.extend(locations);
        } else {
            ranks.insert(text.to_owned(), excerpts.len());
            excerpts.push(SearchResult {
                text: text.to_owned(),
                locations: locations.collect(),
                score: parent.score,
            });
        }
    }
    for excerpt in &mut excerpts {
        excerpt.locations.sort_unstable_by(|a, b| {
            (&a.source_id, &a.revision, a.start, a.end).cmp(&(
                &b.source_id,
                &b.revision,
                b.start,
                b.end,
            ))
        });
        excerpt.locations.dedup();
    }
    excerpts
}

#[cfg(test)]
mod tests {
    use super::*;
    use nqt_core::Location;

    fn result(text: &str, occurrences: &[(&str, usize)], score: f64) -> SearchResult {
        SearchResult {
            text: text.into(),
            locations: occurrences
                .iter()
                .map(|&(source, start)| Location {
                    source_id: source.into(),
                    revision: "indexed".into(),
                    start,
                    end: start + text.len(),
                })
                .collect(),
            score,
        }
    }

    #[test]
    fn extraction_filters_final_unicode_text_and_merges_parent_locations() {
        let query = Query {
            text: "hosting".into(),
            require: vec!["PRILIS DRAHY".into()],
            exclude: vec!["Azure".into()],
            ..Query::default()
        };
        let answer = "Hosting byl příliš drahý.";
        let lead = "Žádné změny. ";
        let first = format!("{lead}{answer} Azure byl levný.");
        let second = format!("{answer} Migrace proběhla.");
        let results = extract(
            vec![
                result(&first, &[("a", 9), ("b", 7)], 0.02),
                result(&second, &[("c", 1)], 0.01),
                result("Hosting byl levný.", &[("d", 3)], 0.005),
            ],
            &query,
            |_| 100,
        );
        assert_eq!(results.len(), 1);
        let excerpt = &results[0];
        assert_eq!(excerpt.text, answer);
        assert_eq!(excerpt.score, 0.02);
        assert_eq!(
            excerpt
                .locations
                .iter()
                .map(|loc| (loc.source_id.as_str(), loc.start, loc.end))
                .collect::<Vec<_>>(),
            [
                ("a", 9 + lead.len(), 9 + lead.len() + answer.len()),
                ("b", 7 + lead.len(), 7 + lead.len() + answer.len()),
                ("c", 1, 1 + answer.len())
            ]
        );
    }

    #[test]
    fn preserves_whole_sources_and_falls_back_when_no_terms_match() {
        let whole = "Hosting changes. Poznámky k migraci.";
        let partial = "Smlouva skončila. Přesun proběhl ve čtvrtek.";
        let results = extract(
            vec![
                result(whole, &[("whole", 0)], 2.0),
                result(partial, &[("partial", 1)], 1.0),
            ],
            &Query {
                text: "hosting".into(),
                ..Query::default()
            },
            |id| if id == "whole" { whole.len() } else { 100 },
        );
        assert_eq!(
            results
                .iter()
                .map(|result| result.text.as_str())
                .collect::<Vec<_>>(),
            [whole, partial]
        );
    }
}
