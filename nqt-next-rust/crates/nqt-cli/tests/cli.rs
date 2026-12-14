use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use nqt_core::{IndexConfig, Source, SourceEvent, SyncReport};
use nqt_local::{Embedder, Engine, model::reference_config};

struct TestEmbedder(usize);

impl Embedder for TestEmbedder {
    fn fits_passage(&mut self, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn embed_passages(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let mut vector = vec![0.0; self.0];
        vector[0] = 1.0;
        Ok(vec![vector; inputs.len()])
    }

    fn embed_query(&mut self, _: &str) -> Result<Vec<f32>, String> {
        unreachable!()
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    indexes: PathBuf,
    missing_model: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("notes");
        fs::create_dir(&root).unwrap();
        Self {
            root,
            indexes: temp.path().join("indexes"),
            missing_model: temp.path().join("missing_model"),
            _temp: temp,
        }
    }

    fn command(&self, cwd: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nqt"));
        command
            .current_dir(cwd)
            .arg("--index-dir")
            .arg(&self.indexes)
            .arg("--offline");
        command
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> Output {
        self.command(cwd)
            .arg("--model-dir")
            .arg(&self.missing_model)
            .args(args)
            .output()
            .unwrap()
    }

    fn index_path(&self) -> PathBuf {
        let files = fs::read_dir(&self.indexes)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "sqlite3"))
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 1);
        files[0].clone()
    }

    fn seed(&self, path: &Path, config: IndexConfig, notes: &[(&str, &str)]) {
        let embedder = Box::new(TestEmbedder(config.dimensions));
        Engine::open(path, config, embedder)
            .unwrap()
            .sync(notes.iter().map(|(id, text)| {
                SourceEvent::Source(Source {
                    id: (*id).into(),
                    text: (*text).into(),
                })
            }))
            .unwrap();
    }
}

fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn failure(output: Output, message: &str) -> Output {
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "{stderr}");
    output
}

fn report(output: Output) -> SyncReport {
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value["discovery_ms"].as_u64().unwrap() <= value["command_ms"].as_u64().unwrap());
    serde_json::from_value(value).unwrap()
}

#[test]
fn finds_nearest_initialized_ancestor_and_keeps_roots_independent() {
    let fixture = Fixture::new();
    let nested = fixture.root.join("nested");
    let child = nested.join("child");
    fs::create_dir_all(&child).unwrap();
    failure(
        fixture.run(&child, &["query", "test", "--json"]),
        "run nqt index first",
    );
    assert!(!fixture.indexes.exists());

    success(fixture.run(&fixture.root, &["index"]));
    fs::write(fixture.root.join("broken.txt"), [0xff]).unwrap();
    let incomplete = failure(fixture.run(&child, &["index"]), "incomplete");
    assert!(report(incomplete).issues[0].contains("broken.txt"));

    success(fixture.run(&fixture.root, &["index", "--root", "nested"]));
    assert_eq!(report(success(fixture.run(&child, &["index"]))).seen, 0);
    let outer = fixture.run(&child, &["index", "--root", "../.."]);
    assert!(report(failure(outer, "incomplete")).issues[0].contains("broken.txt"));
}

#[test]
fn unchanged_sync_does_not_read_assets_and_incomplete_scan_retains_unseen_sources() {
    let fixture = Fixture::new();
    success(fixture.run(&fixture.root, &["index"]));
    let notes = [("one.txt", "náklady"), ("two.md", "server")];
    fixture.seed(&fixture.index_path(), reference_config(), &notes);
    for (path, text) in notes {
        fs::write(fixture.root.join(path), text).unwrap();
    }
    let unchanged = report(success(fixture.run(&fixture.root, &["index"])));
    assert_eq!(unchanged.unchanged, 2);
    assert_eq!(unchanged.model_initializations, 0);

    let one = fixture.root.join("one.txt");
    fs::write(&one, [0xff]).unwrap();
    fs::remove_file(fixture.root.join("two.md")).unwrap();
    let incomplete = report(failure(
        fixture.run(&fixture.root, &["index"]),
        "incomplete",
    ));
    assert_eq!(incomplete.deleted, 0);
    assert!(incomplete.issues[0].contains("one.txt"));

    fs::write(one, "náklady").unwrap();
    let complete = report(success(fixture.run(&fixture.root, &["index"])));
    assert_eq!(complete.unchanged, 1);
    assert_eq!(complete.deleted, 1);
}

#[cfg(feature = "onnx")]
#[test]
fn onnx_index_rejects_candle_and_unchanged_sync_needs_no_runtime_assets() {
    let fixture = Fixture::new();
    success(fixture.run(&fixture.root, &["index", "--runtime", "onnx-cpu"]));
    let config = nqt_local::model::InferenceRuntime::OnnxCpu.index_config();
    fixture.seed(&fixture.index_path(), config, &[("note.txt", "Náklady")]);
    fs::write(fixture.root.join("note.txt"), "Náklady").unwrap();

    let unchanged = report(success(
        fixture.run(&fixture.root, &["index", "--runtime", "onnx-cpu"]),
    ));
    assert_eq!(unchanged.unchanged, 1);
    assert_eq!(unchanged.model_initializations, 0);
    failure(
        fixture.run(&fixture.root, &["query", "Náklady"]),
        "no compatible query model",
    );
    failure(
        fixture.run(
            &fixture.root,
            &["query", "Náklady", "--runtime", "onnx-cpu"],
        ),
        "cannot read model asset",
    );
}

#[test]
fn invalid_explicit_root_does_not_modify_an_existing_index() {
    let fixture = Fixture::new();
    success(fixture.run(&fixture.root, &["index"]));
    let note = ("one.txt", "náklady");
    fixture.seed(&fixture.index_path(), reference_config(), &[note]);
    fs::write(fixture.root.join(note.0), note.1).unwrap();

    let moved = fixture.root.with_file_name("moved");
    fs::rename(&fixture.root, &moved).unwrap();
    failure(
        fixture.run(&moved, &["index", "--root", "../notes"]),
        "could not resolve knowledge base root",
    );
    fs::write(&fixture.root, "not a directory").unwrap();
    failure(
        fixture.run(&moved, &["index", "--root", "../notes", "--rebuild"]),
        "knowledge base root is not a directory",
    );
    fs::remove_file(&fixture.root).unwrap();
    fs::rename(moved, &fixture.root).unwrap();
    assert_eq!(
        report(success(fixture.run(&fixture.root, &["index"]))).unchanged,
        1
    );
}

#[test]
fn old_chunking_can_query_but_requires_explicit_rebuild_to_sync() {
    let fixture = Fixture::new();
    success(fixture.run(&fixture.root, &["index"]));
    let index = fixture.index_path();
    fs::remove_file(&index).unwrap();
    let mut previous = reference_config();
    previous.chunking += 1;
    fixture.seed(&index, previous.clone(), &[("note.txt", "source")]);
    failure(
        fixture.run(&fixture.root, &["index"]),
        "nqt index --rebuild",
    );
    failure(
        fixture.run(&fixture.root, &["query", "source", "--json"]),
        "cannot read model asset",
    );

    let invalid = fixture.root.join("invalid.txt");
    fs::write(&invalid, [0xff]).unwrap();
    failure(
        fixture.run(&fixture.root, &["index", "--rebuild"]),
        "incomplete",
    );
    assert_eq!(Engine::read_config(&index).unwrap(), previous);

    fs::remove_file(invalid).unwrap();
    success(fixture.run(&fixture.root, &["index", "--rebuild"]));
    assert_eq!(Engine::read_config(&index).unwrap(), reference_config());
}

#[test]
fn incompatible_model_has_a_clear_query_error() {
    let fixture = Fixture::new();
    success(fixture.run(&fixture.root, &["index"]));
    let index = fixture.index_path();
    fs::remove_file(&index).unwrap();
    let mut previous = reference_config();
    previous.model = "unavailable-model".into();
    fixture.seed(&index, previous, &[]);
    let output = failure(
        fixture.run(&fixture.root, &["query", "source", "--json"]),
        "no compatible query model",
    );
    assert!(output.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn default_index_storage_is_outside_the_knowledge_base() {
    let fixture = Fixture::new();
    let data_home = fixture.indexes.with_file_name("data");
    let output = Command::new(env!("CARGO_BIN_EXE_nqt"))
        .current_dir(&fixture.root)
        .env("XDG_DATA_HOME", &data_home)
        .args(["index", "--offline"])
        .output()
        .unwrap();
    let stored = data_home.join("nqt").join("indexes");
    assert_eq!(report(success(output)).seen, 0);
    assert_eq!(
        fs::read_dir(stored)
            .unwrap()
            .filter(|entry| entry
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "sqlite3"))
            .count(),
        1
    );
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn offline_does_not_download_and_explicit_local_assets_are_verified() {
    let fixture = Fixture::new();
    let cache_home = fixture.indexes.with_file_name("cache");
    fs::write(fixture.root.join("note.txt"), "A test note").unwrap();
    let output = fixture
        .command(&fixture.root)
        .env("XDG_CACHE_HOME", &cache_home)
        .arg("index")
        .output()
        .unwrap();
    let missing = report(failure(output, "incomplete"));
    assert!(missing.issues[0].contains("is not cached"));
    assert!(!cache_home.exists());

    fs::create_dir(&fixture.missing_model).unwrap();
    for (name, _) in nqt_local::model::ASSETS {
        fs::write(fixture.missing_model.join(name), "bad").unwrap();
    }
    let invalid = report(failure(
        fixture.run(&fixture.root, &["index"]),
        "incomplete",
    ));
    assert!(invalid.issues[0].contains("failed SHA-256 verification"));
}

#[test]
#[ignore = "requires NQT_MODEL_DIR with the pinned model assets"]
fn offline_cli_query_uses_the_index_without_rescanning() {
    let model = PathBuf::from(std::env::var_os("NQT_MODEL_DIR").expect("set NQT_MODEL_DIR"))
        .canonicalize()
        .unwrap();
    let fixture = Fixture::new();
    let note = fixture.root.join("notes.txt");
    let original = "Přešli jsme na Hetzner, protože AWS byl příliš drahý.";
    fs::write(&note, original).unwrap();
    let run = |args: &[&str]| {
        success(
            fixture
                .command(&fixture.root)
                .arg("--model-dir")
                .arg(&model)
                .args(args)
                .output()
                .unwrap(),
        )
    };
    assert_eq!(report(run(&["index"])).changed, 1);
    fs::write(&note, "The original passage was removed from this file.").unwrap();

    let output = run(&[
        "query",
        "Why did we move from AWS to Hetzner?",
        "--json",
        "--timings",
        "--hint",
        "Hetzner",
        "--require",
        "PRILIS DRAHY",
        "--exclude",
        "removed",
        "--limit",
        "1",
    ]);
    let results: Vec<nqt_core::SearchResult> = serde_json::from_slice(&output.stdout).unwrap();
    let timings: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert!(timings["model_initialization_ms"].is_u64());
    assert!(timings["semantic_ms"].is_u64());
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text, original);
    assert_eq!(results[0].locations[0].source_id, "notes.txt");
    assert_eq!(results[0].locations[0].end, original.len());
}
