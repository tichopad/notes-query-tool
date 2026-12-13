use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::{Location, Query, SearchResult, Source, evaluation::JudgedSpan, source_revision};

/// Evaluation set of a case. Public datasets must label every case; the
/// handcrafted M1 fixture omits it and forms one implicit set.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaseSet {
    Calibration,
    HeldOut,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DatasetLanguage {
    Cs,
    En,
}

/// Origin of one corpus document. Empty provenance marks a handcrafted dataset.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Provenance {
    pub source_id: String,
    pub title: String,
    pub language: DatasetLanguage,
    pub url: String,
    pub revision: String,
    pub license: String,
    /// Acquisition date, YYYY-MM-DD.
    pub fetched: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DatasetManifest {
    pub name: String,
    #[serde(default)]
    pub provenance: Vec<Provenance>,
}

/// A corpus file with the revision recorded for span checks.
#[derive(Clone, Debug)]
pub struct DatasetSource {
    pub source: Source,
    pub revision: String,
}

/// One judged case. Empty `judgments` means explicitly unanswerable.
#[derive(Clone, Debug)]
pub struct Case {
    pub id: String,
    pub slice: String,
    pub set: Option<CaseSet>,
    pub query: Query,
    pub judgments: Vec<JudgedSpan>,
}

impl Case {
    /// All judged spans as plain locations for binary scoring.
    pub fn locations(&self) -> Vec<Location> {
        self.judgments
            .iter()
            .map(|span| span.location.clone())
            .collect()
    }

    pub fn is_unanswerable(&self) -> bool {
        self.judgments.is_empty()
    }
}

#[derive(Debug)]
pub struct LoadedDataset {
    pub manifest: DatasetManifest,
    /// Every corpus file by file name.
    pub sources: BTreeMap<String, DatasetSource>,
    pub cases: Vec<Case>,
}

impl LoadedDataset {
    /// Cases grouped by evaluation set; `None` is the implicit handcrafted set.
    pub fn cases_by_set(&self) -> BTreeMap<Option<CaseSet>, Vec<&Case>> {
        let mut grouped: BTreeMap<Option<CaseSet>, Vec<&Case>> = BTreeMap::new();
        for case in &self.cases {
            grouped.entry(case.set).or_default().push(case);
        }
        grouped
    }

    /// Cases grouped by slice label.
    pub fn cases_by_slice(&self) -> BTreeMap<&str, Vec<&Case>> {
        let mut grouped: BTreeMap<&str, Vec<&Case>> = BTreeMap::new();
        for case in &self.cases {
            grouped.entry(case.slice.as_str()).or_default().push(case);
        }
        grouped
    }
}

/// Load and validate a dataset directory: `corpus/` source files plus
/// `manifest.json` and `cases.json`. Every annotation is resolved against the
/// corpus before scoring, so byte offsets and revisions are checked up front.
pub fn load_dataset(dir: &Path) -> Result<LoadedDataset> {
    let manifest_path = dir.join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading {}", manifest_path.display()))?;
    let manifest: DatasetManifest = serde_json::from_str(&raw)
        .with_context(|| format!("invalid {}", manifest_path.display()))?;
    let sources = read_corpus(&dir.join("corpus"))?;
    for entry in &manifest.provenance {
        ensure!(
            sources.contains_key(&entry.source_id),
            "manifest provenance source {} is not in corpus/",
            entry.source_id
        );
        ensure!(
            valid_date(&entry.fetched),
            "manifest provenance source {} has a fetched date {} that is not YYYY-MM-DD",
            entry.source_id,
            entry.fetched
        );
    }
    let cases_path = dir.join("cases.json");
    let cases = read_cases(&cases_path, &manifest, &sources)?;
    Ok(LoadedDataset {
        manifest,
        sources,
        cases,
    })
}

/// Check engine results against the dataset: every location must point into
/// the named corpus file at the recorded revision with exactly the result text.
pub fn validate_results(
    results: &[SearchResult],
    sources: &BTreeMap<String, DatasetSource>,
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

fn read_corpus(dir: &Path) -> Result<BTreeMap<String, DatasetSource>> {
    ensure!(dir.is_dir(), "missing corpus directory {}", dir.display());
    let mut sources = BTreeMap::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let file_name = entry.file_name();
        // Hidden entries are never dataset sources.
        if file_name.as_encoded_bytes().starts_with(b".") || !entry.file_type()?.is_file() {
            continue;
        }
        let name = file_name
            .into_string()
            .map_err(|_| anyhow::anyhow!("non-UTF-8 corpus file name in {}", dir.display()))?;
        let path = entry.path();
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let revision = source_revision(&text);
        sources.insert(
            name.clone(),
            DatasetSource {
                source: Source { id: name, text },
                revision,
            },
        );
    }
    ensure!(
        !sources.is_empty(),
        "empty corpus directory {}",
        dir.display()
    );
    Ok(sources)
}

#[derive(Deserialize)]
struct RawCase {
    id: String,
    slice: String,
    set: Option<String>,
    query: Query,
    relevant: Vec<RawRelevant>,
}

#[derive(Deserialize)]
struct RawRelevant {
    source: String,
    text: String,
    grade: Option<u8>,
}

fn read_cases(
    path: &Path,
    manifest: &DatasetManifest,
    sources: &BTreeMap<String, DatasetSource>,
) -> Result<Vec<Case>> {
    let raw = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let raw: Vec<RawCase> =
        serde_json::from_str(&raw).with_context(|| format!("invalid {}", path.display()))?;
    let public = !manifest.provenance.is_empty();
    let mut ids = BTreeSet::new();
    let mut cases = Vec::with_capacity(raw.len());
    for raw_case in raw {
        let id = raw_case.id;
        ensure!(ids.insert(id.clone()), "duplicate case id {id}");
        ensure!(
            !raw_case.query.text.trim().is_empty(),
            "case {id}: empty query text"
        );
        let set = match raw_case.set {
            Some(value) => Some(parse_set(&id, &value)?),
            None => {
                ensure!(
                    !public,
                    "case {id}: public datasets must set \"set\" to calibration or held-out"
                );
                None
            }
        };
        let mut judgments = Vec::with_capacity(raw_case.relevant.len());
        for relevant in raw_case.relevant {
            let source = sources
                .get(&relevant.source)
                .with_context(|| format!("case {id}: unknown source {}", relevant.source))?;
            ensure!(
                !relevant.text.is_empty(),
                "case {id}: empty quote in {}",
                relevant.source
            );
            if let Some(grade) = relevant.grade {
                ensure!(
                    (1..=3).contains(&grade),
                    "case {id}: grade {grade} in {} is outside 1..=3",
                    relevant.source
                );
            }
            let text = &source.source.text;
            let mut occurrences = text.match_indices(&relevant.text);
            let (start, _) = occurrences
                .next()
                .with_context(|| format!("case {id}: quote missing from {}", relevant.source))?;
            ensure!(
                occurrences.next().is_none(),
                "case {id}: quote occurs more than once in {}",
                relevant.source
            );
            judgments.push(JudgedSpan {
                location: Location {
                    source_id: relevant.source,
                    revision: source.revision.clone(),
                    start,
                    end: start + relevant.text.len(),
                },
                grade: relevant.grade,
            });
        }
        cases.push(Case {
            id,
            slice: raw_case.slice,
            set,
            query: raw_case.query,
            judgments,
        });
    }
    Ok(cases)
}

fn parse_set(case_id: &str, value: &str) -> Result<CaseSet> {
    match value {
        "calibration" => Ok(CaseSet::Calibration),
        "held-out" => Ok(CaseSet::HeldOut),
        other => bail!("case {case_id}: unknown set {other:?}; expected calibration or held-out"),
    }
}

fn valid_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluation::score_case;
    use std::path::PathBuf;

    fn write_dataset(dir: &Path, corpus: &[(&str, &str)], manifest: &str, cases: &str) -> PathBuf {
        let corpus_dir = dir.join("corpus");
        fs::create_dir_all(&corpus_dir).unwrap();
        for (name, text) in corpus {
            fs::write(corpus_dir.join(name), text).unwrap();
        }
        fs::write(dir.join("manifest.json"), manifest).unwrap();
        fs::write(dir.join("cases.json"), cases).unwrap();
        dir.to_path_buf()
    }

    fn handcrafted_dataset(dir: &Path) -> PathBuf {
        write_dataset(
            dir,
            &[("a.md", "První řádek má háčky.\nDruhý řádek je klidný.\n")],
            r#"{"name": "handcrafted", "provenance": []}"#,
            r#"[
                {
                    "id": "tea",
                    "slice": "cs",
                    "query": {"text": "Kde je čaj?"},
                    "relevant": [{"source": "a.md", "text": "První řádek má háčky."}]
                },
                {
                    "id": "silent",
                    "slice": "cs",
                    "query": {"text": "Kolik je hodin?"},
                    "relevant": []
                }
            ]"#,
        )
    }

    #[test]
    fn byte_offsets_roundtrip_through_multibyte_text() {
        let dir = tempfile::tempdir().unwrap();
        // The prefix is 9 characters but 18 bytes, so byte and char offsets differ.
        let prefix = "ěščřžýáíé";
        let quote = "ňů";
        let text = format!("{prefix}{quote} konec");
        let path = write_dataset(
            dir.path(),
            &[("cs.md", &text)],
            r#"{"name": "d", "provenance": []}"#,
            r#"[{
                "id": "diacritics",
                "slice": "cs",
                "query": {"text": "co?"},
                "relevant": [{"source": "cs.md", "text": "ňů"}]
            }]"#,
        );
        let dataset = load_dataset(&path).unwrap();
        let location = &dataset.cases[0].judgments[0].location;
        assert_eq!(location.start, prefix.len());
        assert_eq!(location.end, prefix.len() + quote.len());
        assert_eq!(&text[location.start..location.end], quote);
        assert_eq!(location.revision, source_revision(&text));
    }

    #[test]
    fn loads_cases_grouped_by_set_and_slice() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = r#"{
            "name": "public",
            "provenance": [{
                "source_id": "a.md",
                "title": "A",
                "language": "cs",
                "url": "https://example.com/a",
                "revision": "r1",
                "license": "CC0",
                "fetched": "2026-12-13"
            }]
        }"#;
        let path = write_dataset(
            dir.path(),
            &[("a.md", "Jeden odstavec.\nDruhý odstavec.\n")],
            manifest,
            r#"[
                {
                    "id": "cal",
                    "slice": "en",
                    "set": "calibration",
                    "query": {"text": "first"},
                    "relevant": [{"source": "a.md", "text": "Jeden odstavec.", "grade": 3}]
                },
                {
                    "id": "held",
                    "slice": "cs",
                    "set": "held-out",
                    "query": {"text": "second"},
                    "relevant": [{"source": "a.md", "text": "Druhý odstavec.", "grade": 2}]
                },
                {
                    "id": "held-two",
                    "slice": "cs",
                    "set": "held-out",
                    "query": {"text": "third"},
                    "relevant": []
                }
            ]"#,
        );
        let dataset = load_dataset(&path).unwrap();
        let by_set = dataset.cases_by_set();
        assert_eq!(by_set[&Some(CaseSet::Calibration)][0].id, "cal");
        assert_eq!(by_set[&Some(CaseSet::HeldOut)].len(), 2);
        assert_eq!(by_set[&Some(CaseSet::HeldOut)][1].id, "held-two");
        assert!(by_set[&Some(CaseSet::HeldOut)][1].is_unanswerable());
        let by_slice = dataset.cases_by_slice();
        assert_eq!(by_slice["cs"].len(), 2);
        assert_eq!(by_slice["en"].len(), 1);
        assert_eq!(dataset.cases[0].judgments[0].grade, Some(3));
        assert_eq!(dataset.manifest.provenance[0].source_id, "a.md");
    }

    #[test]
    fn unanswerable_cases_score_as_flagged_by_the_loader() {
        let dir = tempfile::tempdir().unwrap();
        let path = handcrafted_dataset(dir.path());
        let dataset = load_dataset(&path).unwrap();
        let silent = dataset.cases.iter().find(|c| c.id == "silent").unwrap();
        assert!(silent.is_unanswerable());
        let result = SearchResult {
            text: "cokoliv".into(),
            locations: vec![Location {
                source_id: "a.md".into(),
                revision: dataset.sources["a.md"].revision.clone(),
                start: 0,
                end: 7,
            }],
            score: 1.0,
        };
        let score = score_case(&silent.locations(), &[result]);
        assert!(score.false_positive);
        assert!(!score_case(&silent.locations(), &[]).false_positive);
    }

    #[test]
    fn duplicate_case_ids_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_dataset(
            dir.path(),
            &[("a.md", "text")],
            r#"{"name": "d", "provenance": []}"#,
            r#"[
                {"id": "x", "slice": "s", "query": {"text": "a"}, "relevant": []},
                {"id": "x", "slice": "s", "query": {"text": "b"}, "relevant": []}
            ]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(error.contains("duplicate case id x"), "{error}");
    }

    #[test]
    fn missing_and_ambiguous_quotes_name_the_case_and_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_dataset(
            dir.path(),
            &[("a.md", "tady je to jednou a tady je to jednou")],
            r#"{"name": "d", "provenance": []}"#,
            r#"[{
                "id": "ambiguous",
                "slice": "s",
                "query": {"text": "q"},
                "relevant": [{"source": "a.md", "text": "tady je to jednou"}]
            }]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(error.contains("more than once in a.md"), "{error}");

        let path = write_dataset(
            dir.path(),
            &[("a.md", "něco jiného")],
            r#"{"name": "d", "provenance": []}"#,
            r#"[{
                "id": "missing",
                "slice": "s",
                "query": {"text": "q"},
                "relevant": [{"source": "a.md", "text": "není tu"}]
            }]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(
            error.contains("case missing") && error.contains("a.md"),
            "{error}"
        );
    }

    #[test]
    fn grades_must_be_between_one_and_three() {
        let dir = tempfile::tempdir().unwrap();
        for grade in [0, 4] {
            let path = write_dataset(
                dir.path(),
                &[("a.md", "text")],
                r#"{"name": "d", "provenance": []}"#,
                &format!(
                    r#"[{{
                        "id": "graded",
                        "slice": "s",
                        "query": {{"text": "q"}},
                        "relevant": [{{"source": "a.md", "text": "text", "grade": {grade}}}]
                    }}]"#
                ),
            );
            let error = load_dataset(&path).unwrap_err().to_string();
            assert!(
                error.contains(&format!("grade {grade}")) && error.contains("1..=3"),
                "{error}"
            );
        }
    }

    #[test]
    fn empty_query_text_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_dataset(
            dir.path(),
            &[("a.md", "text")],
            r#"{"name": "d", "provenance": []}"#,
            r#"[{"id": "x", "slice": "s", "query": {"text": "  "}, "relevant": []}]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(error.contains("empty query text"), "{error}");
    }

    #[test]
    fn public_datasets_require_a_set_label() {
        let manifest = r#"{
            "name": "public",
            "provenance": [{
                "source_id": "a.md",
                "title": "A",
                "language": "en",
                "url": "https://example.com/a",
                "revision": "r1",
                "license": "CC0",
                "fetched": "2026-12-13"
            }]
        }"#;
        let dir = tempfile::tempdir().unwrap();
        let path = write_dataset(
            dir.path(),
            &[("a.md", "text")],
            manifest,
            r#"[{"id": "x", "slice": "s", "query": {"text": "q"}, "relevant": []}]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(error.contains("must set \"set\""), "{error}");

        let path = write_dataset(
            dir.path(),
            &[("a.md", "text")],
            manifest,
            r#"[{"id": "x", "slice": "s", "set": "validation", "query": {"text": "q"}, "relevant": []}]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(error.contains("unknown set"), "{error}");
    }

    #[test]
    fn provenance_sources_must_exist_in_the_corpus() {
        let manifest = r#"{
            "name": "public",
            "provenance": [{
                "source_id": "gone.md",
                "title": "Gone",
                "language": "en",
                "url": "https://example.com/gone",
                "revision": "r1",
                "license": "CC0",
                "fetched": "2026-12-13"
            }]
        }"#;
        let dir = tempfile::tempdir().unwrap();
        let path = write_dataset(
            dir.path(),
            &[("a.md", "text")],
            manifest,
            r#"[{"id": "x", "slice": "s", "set": "held-out", "query": {"text": "q"}, "relevant": []}]"#,
        );
        let error = load_dataset(&path).unwrap_err().to_string();
        assert!(error.contains("gone.md"), "{error}");
    }
}
