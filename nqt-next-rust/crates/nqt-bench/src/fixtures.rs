use std::{fs, path::Path};

use anyhow::Result;

use crate::dataset::{LoadedDataset, load_dataset};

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
const MANIFEST: &str = include_str!("../fixtures/manifest.json");
const CASES: &str = include_str!("../fixtures/cases.json");

/// Materialize the embedded handcrafted fixture as a dataset in `dir` and
/// load it through the shared loader, so the bench validates annotations
/// exactly like any other dataset.
pub fn load(dir: &Path) -> Result<LoadedDataset> {
    let corpus = dir.join("corpus");
    fs::create_dir(&corpus)?;
    for (name, text) in SOURCES {
        fs::write(corpus.join(name), text)?;
    }
    fs::write(dir.join("manifest.json"), MANIFEST)?;
    fs::write(dir.join("cases.json"), CASES)?;
    load_dataset(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixture_judgment_resolves_to_its_original_source() {
        let dir = tempfile::tempdir().unwrap();
        let dataset = load(dir.path()).unwrap();
        assert_eq!(dataset.sources.len(), SOURCES.len());
        assert!((20..=30).contains(&dataset.cases.len()));
        assert!(dataset.cases.iter().any(|case| case.judgments.is_empty()));
        assert!(dataset.cases.iter().any(|case| case.judgments.len() > 1));
    }
}
