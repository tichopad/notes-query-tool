use std::{env, path::Path, process::Command};

use nqt_core::{IndexConfig, Query, Source, SourceEvent};
use nqt_local::{Embedder, Engine};

const FILES: usize = 256;
const CHILD_INDEX: &str = "NQT_TEST_INTERRUPTION_INDEX";
const COMPLETED: &str = "A completed entry.";
const OLD: &str = "The original target.";
const NEW: &str = "The replacement target.";

struct TestModel;

impl Embedder for TestModel {
    fn fits_passage(&mut self, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn embed_passages(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if env::var_os(CHILD_INDEX).is_some() && inputs.iter().any(|text| text.contains(NEW)) {
            std::process::exit(73);
        }
        Ok(vec![vec![1.0]; inputs.len()])
    }

    fn embed_query(&mut self, _: &str) -> Result<Vec<f32>, String> {
        Ok(vec![1.0])
    }
}

fn open(index: &Path) -> Engine {
    Engine::open(
        index,
        IndexConfig {
            model: "test".into(),
            revision: "1".into(),
            tokenizer: "test".into(),
            preprocessing: 1,
            normalization: 1,
            chunking: 1,
            chunk_variant: Default::default(),
            dimensions: 1,
        },
        Box::new(TestModel),
    )
    .unwrap()
}

fn source(id: &str, text: &str) -> SourceEvent {
    SourceEvent::Source(Source {
        id: id.into(),
        text: text.into(),
    })
}

fn updated() -> impl Iterator<Item = SourceEvent> {
    (0..FILES)
        .map(|index| source(&format!("{index}.txt"), COMPLETED))
        .chain([source("target.txt", NEW)])
}

fn occurrence_count(engine: &mut Engine, text: &str) -> usize {
    engine
        .query(&Query {
            text: text.into(),
            require: vec![text.into()],
            ..Query::default()
        })
        .unwrap()
        .iter()
        .map(|passage| passage.locations.len())
        .sum()
}

#[test]
fn abrupt_exit_preserves_committed_files_and_allows_resume() {
    if let Some(index) = env::var_os(CHILD_INDEX) {
        open(Path::new(&index)).sync(updated()).unwrap();
        panic!("child should exit during inference");
    }

    let directory = tempfile::tempdir().unwrap();
    let index = directory.path().join("notes.sqlite3");
    open(&index).sync([source("target.txt", OLD)]).unwrap();
    let status = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "abrupt_exit_preserves_committed_files_and_allows_resume",
        ])
        .env(CHILD_INDEX, &index)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));

    let mut engine = open(&index);
    let retained = occurrence_count(&mut engine, COMPLETED);
    assert!(retained > 0 && retained <= FILES);
    assert_eq!(occurrence_count(&mut engine, OLD), 1);
    assert_eq!(occurrence_count(&mut engine, NEW), 0);

    let report = engine.sync(updated()).unwrap();
    assert_eq!(report.unchanged as usize, retained);
    assert_eq!(occurrence_count(&mut engine, COMPLETED), FILES);
    assert_eq!(occurrence_count(&mut engine, OLD), 0);
    assert_eq!(occurrence_count(&mut engine, NEW), 1);
}
