use std::iter;
use std::path::Path;
use std::process::Command;

use nqt_core::{IndexConfig, Query, Source, SourceEvent, source_revision};
use tempfile::tempdir;

use crate::{Embedder, Engine, EngineError};

struct Controlled {
    budget: usize,
    loaded: bool,
    exit_at: Option<&'static str>,
    before_query: Option<Box<dyn FnOnce()>>,
}

impl Default for Controlled {
    fn default() -> Self {
        Self {
            budget: 120,
            loaded: false,
            exit_at: None,
            before_query: None,
        }
    }
}

impl Embedder for Controlled {
    fn fits_passage(&mut self, input: &str) -> Result<bool, String> {
        Ok(input.len() <= self.budget)
    }

    fn embed_passages(&mut self, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
        self.loaded = true;
        if inputs.iter().any(|input| input.contains("BROKEN")) {
            return Err("unavailable passage model".into());
        }
        if self
            .exit_at
            .is_some_and(|marker| inputs.iter().any(|input| input.contains(marker)))
        {
            std::process::exit(86);
        }
        Ok(inputs
            .iter()
            .map(|input| {
                if input.contains("LOW") || input.contains("needle42") {
                    vec![0.0, 3.0]
                } else {
                    vec![2.0, 0.0]
                }
            })
            .collect())
    }

    fn embed_query(&mut self, input: &str) -> Result<Vec<f32>, String> {
        self.loaded = true;
        if let Some(callback) = self.before_query.take() {
            callback();
        }
        match input {
            "broken inference" => Err("unavailable query model".into()),
            "unanswerable astronomy" => Ok(vec![-1.0, -1.0]),
            _ => Ok(vec![4.0, 0.0]),
        }
    }

    fn model_initializations(&self) -> u64 {
        u64::from(self.loaded)
    }

    fn model_initialization_ms(&self) -> u64 {
        if self.loaded { 7 } else { 0 }
    }
}

fn config() -> IndexConfig {
    IndexConfig {
        model: "test".into(),
        revision: "fixed".into(),
        tokenizer: "bytes".into(),
        preprocessing: 1,
        normalization: 1,
        chunking: 1,
        chunk_variant: Default::default(),
        dimensions: 2,
    }
}

fn open(path: &Path) -> Engine {
    Engine::open(path, config(), Box::<Controlled>::default()).unwrap()
}

fn source(id: &str, text: &str) -> SourceEvent {
    SourceEvent::Source(Source {
        id: id.into(),
        text: text.into(),
    })
}

fn question(text: &str) -> Query {
    Query {
        text: text.into(),
        ..Query::default()
    }
}

#[test]
fn progress_counts_processed_files_and_only_committed_embeddings() {
    let dir = tempdir().unwrap();
    let mut engine = open(&dir.path().join("notes.sqlite"));
    engine.sync([source("old", "Existing")]).unwrap();
    let mut counts = Vec::new();
    let report = engine
        .sync_with_progress(
            [
                source("old", "Existing"),
                source("new", "New evidence"),
                source("copy", "New evidence"),
                source("failed", "BROKEN"),
            ],
            |r| counts.push((r.seen, r.embedded, r.reused, r.issue_count)),
        )
        .unwrap();
    assert_eq!(
        counts,
        [(1, 0, 0, 0), (2, 1, 0, 0), (3, 1, 1, 0), (4, 1, 1, 1)]
    );
    assert_eq!((report.changed, report.unchanged), (2, 1));
}

#[test]
fn files_sync_incrementally_and_incomplete_scans_preserve_unseen_files() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    assert!(Engine::read_config(&path).is_err());
    assert!(!path.exists());
    let mut engine = open(&path);
    let old = "Přešli jsme na Hetzner, protože AWS byl příliš drahý.";
    let other = "Keep this if traversal fails.";
    let report = engine
        .sync([source("old", old), source("keep", other)])
        .unwrap();
    assert_eq!(
        (
            report.changed,
            report.embedded,
            report.model_initializations
        ),
        (2, 2, 1)
    );
    assert_eq!(report.model_initialization_ms, 7);
    drop(engine);

    let mut engine = open(&path);
    let report = engine
        .sync([source("old", old), source("keep", other)])
        .unwrap();
    assert_eq!(
        (
            report.unchanged,
            report.embedded,
            report.model_initializations
        ),
        (2, 0, 0)
    );
    assert_eq!(report.model_initialization_ms, 0);
    let report = engine
        .sync([
            source("moved", old),
            source("bad", "BROKEN"),
            SourceEvent::Incomplete("missing directory".into()),
            source("added", "Successfully discovered despite failure."),
        ])
        .unwrap();
    assert_eq!(
        (report.seen, report.changed, report.reused, report.deleted),
        (3, 2, 1, 0)
    );
    assert_eq!(report.issues.len(), 2);

    let mut query = question("Why did we change hosting?");
    query.require.push("PRILIS DRAHY".into());
    let results = engine.query(&query).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text, old);
    let locations = &results[0].locations;
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0].source_id, "moved");
    assert_eq!(locations[1].source_id, "old");
    for location in locations {
        assert_eq!(location.revision, source_revision(old));
        assert_eq!(&old[location.start..location.end], old);
    }
    let results = engine.query(&question("anything")).unwrap();
    assert!(results.iter().any(|result| result.text == other));
    assert!(
        results
            .iter()
            .any(|result| result.text.starts_with("Successfully"))
    );

    let report = engine.sync([source("moved", old)]).unwrap();
    assert_eq!((report.deleted, report.embedded), (3, 0));
    let results = engine.query(&question("anything")).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].locations.len(), 1);
    assert_eq!(results[0].locations[0].source_id, "moved");
}

#[test]
fn incomplete_scan_reports_a_bounded_sample_without_deleting() {
    let temp = tempfile::tempdir().unwrap();
    let mut engine = open(&temp.path().join("kb.sqlite3"));
    engine.sync([source("keep", "Keep this source.")]).unwrap();
    let failures = (0..100).map(|id| SourceEvent::Incomplete(format!("could not read {id}")));
    let report = engine.sync(failures).unwrap();
    assert_eq!(report.issue_count, 100);
    assert_eq!(report.issues.len(), 32);
    assert_eq!(report.deleted, 0);
    assert_eq!(
        engine.query(&question("anything")).unwrap()[0].text,
        "Keep this source."
    );
}

#[test]
fn reuses_unmodified_model_inputs_and_invalidates_changed_heading_context() {
    let dir = tempdir().unwrap();
    let mut engine = open(&dir.path().join("notes.sqlite"));
    let base = "# Alpha\n\nServis byl přesunut do Prahy bez výpadku.\n\n\
                # Beta\n\nSecond section with stable and independent information about hosting.\n\n";
    let version = format!("{base}# Gamma\n\nAppended information in a separate section.\n");
    let first = engine.sync([source("journal", base)]).unwrap();
    assert_eq!(first.embedded, 2);
    let appended = engine.sync([source("journal", &version)]).unwrap();
    assert_eq!((appended.embedded, appended.reused), (1, 2));
    let renamed = version.replace("Alpha", "Delta");
    let edit = engine.sync([source("journal", &renamed)]).unwrap();
    assert_eq!((edit.embedded, edit.reused), (1, 2));

    let mut query = question("scheduled maintenance");
    query.require.push("Second section".into());
    query.exclude.push("PRAHY".into());
    let results = engine.query(&query).unwrap();
    assert_eq!(results.len(), 1);
    let location = &results[0].locations[0];
    assert!(location.start > 0);
    assert_eq!(location.revision, source_revision(&renamed));
    assert_eq!(results[0].text, renamed[location.start..location.end]);
}

#[test]
fn complete_scan_cleans_up_across_multiple_batches() {
    let dir = tempdir().unwrap();
    let mut engine = open(&dir.path().join("notes.sqlite"));
    let sources = (0..135)
        .map(|index| source(&index.to_string(), &format!("Document {index}")))
        .chain([source("", "Empty identifier"), source("keep", "Keep this")]);
    engine.sync(sources).unwrap();
    let report = engine.sync([source("keep", "Keep this")]).unwrap();
    assert_eq!(report.deleted, 136);
    let results = engine.query(&question("anything")).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text, "Keep this");

    let report = engine.sync([source("again", "Document 134")]).unwrap();
    assert_eq!((report.embedded, report.reused), (1, 0));
}

#[test]
fn both_retrievers_filter_before_cutoff_and_exact_duplicates_do_not_consume_slots() {
    let dir = tempdir().unwrap();
    let mut engine = open(&dir.path().join("notes.sqlite"));
    let corpus = (0..60)
        .map(|index| {
            source(
                &format!("noise-{index}"),
                &format!("Excluded noise {index}."),
            )
        })
        .chain((0..60).map(|index| source(&format!("duplicate-{index}"), "Příliš drahý allowed.")))
        .chain([
            source("semantic", "Další možnost, allowed."),
            source("lexical", "LOW unique deadlock protocol, allowed."),
        ]);
    assert!(engine.sync(corpus).unwrap().issues.is_empty());

    let mut query = question("Where is the deadlock protocol?");
    query.require.push("allowed".into());
    query.exclude.push("excluded".into());
    let results = engine.query(&query).unwrap();
    assert_eq!(results.len(), 3);
    let duplicate = results
        .iter()
        .find(|result| result.text == "Příliš drahý allowed.")
        .unwrap();
    assert_eq!(duplicate.locations.len(), 60);
    assert!(
        results
            .iter()
            .any(|result| result.text.starts_with("Další"))
    );

    let corpus = (0..60)
        .map(|index| {
            source(
                &format!("noise-{index}"),
                &format!("Excluded noise {index} needle42."),
            )
        })
        .chain([source("answer", "Allowed: needle42.")]);
    engine.sync(corpus).unwrap();
    let mut query = question("needle42");
    query.require.push("allowed".into());
    // All vectors for this query's matches are orthogonal to the query vector.
    let results = engine.query(&query).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text, "Allowed: needle42.");
}

#[test]
fn ws5_fusion_and_admission_arms_reorder_and_filter_deterministically() {
    use crate::{ExperimentOptions, LexicalAdmission};
    use nqt_core::Fusion;

    let dir = tempdir().unwrap();
    let mut engine = open(&dir.path().join("notes.sqlite"));
    // "sem" embeds along the query vector; "lex" is orthogonal (LOW) but
    // carries both query terms. Two passages, so each term has doc = 1 and
    // the IDF sum is 2·ln(2) ≈ 1.39.
    engine
        .sync([
            source("sem", "Gamma delta."),
            source("lex", "LOW alpha and beta."),
        ])
        .unwrap();
    let query = question("alpha beta");
    let run = |engine: &mut Engine, options: ExperimentOptions| {
        engine
            .query_experiment_with(&query, options, None)
            .unwrap()
            .0
            .into_iter()
            .map(|result| result.text)
            .collect::<Vec<_>>()
    };
    let options = |fusion, lexical_admission| ExperimentOptions {
        min_cosine: 0.81,
        fusion,
        lexical_admission,
    };

    // Equal RRF ties 1/61 vs 1/61; the lexical rank breaks the tie.
    let reference = options(Fusion::RrfEqual, LexicalAdmission::Evidence);
    assert_eq!(
        run(&mut engine, reference),
        ["LOW alpha and beta.", "Gamma delta."]
    );
    // Semantic-first and 2:1 weighting put the semantic candidate ahead.
    for fusion in [Fusion::SemanticFirst, Fusion::RrfSemanticWeighted] {
        assert_eq!(
            run(&mut engine, options(fusion, LexicalAdmission::Evidence)),
            ["Gamma delta.", "LOW alpha and beta."],
            "{fusion:?}"
        );
    }
    // IDF admission below/above 2·ln(2) keeps/drops the lexical candidate.
    assert_eq!(
        run(
            &mut engine,
            options(Fusion::RrfEqual, LexicalAdmission::idf(1.0).unwrap()),
        )
        .len(),
        2
    );
    assert_eq!(
        run(
            &mut engine,
            options(Fusion::RrfEqual, LexicalAdmission::idf(5.0).unwrap()),
        ),
        ["Gamma delta."]
    );
    // The reference wrapper matches the product default arms.
    assert_eq!(
        run(&mut engine, ExperimentOptions::reference(0.81)),
        run(&mut engine, reference)
    );
}

#[cfg(feature = "sqlite-vec")]
#[test]
fn sqlite_vec_keeps_passage_limits_locations_and_ties_across_sync_and_rebuild() {
    use crate::{QueryDiagnostics, VectorSearch};

    let dir = tempdir().unwrap();
    let create = || {
        (0..80)
            .map(|index| source(&format!("{index:02}"), &format!("Excluded noise {index}.")))
            .chain([
                source("shared-a", "Příliš drahý allowed."),
                source("shared-b", "Příliš drahý allowed."),
                source("other", "LOW allowed."),
            ])
    };
    let path = dir.path().join("vec.sqlite");
    let open_vec = || {
        Engine::open_with_search(
            &path,
            config(),
            Box::<Controlled>::default(),
            VectorSearch::SqliteVec,
        )
        .unwrap()
    };
    let mut reference = open(&dir.path().join("reference.sqlite"));
    let mut variant = open_vec();
    reference.sync(create()).unwrap();
    variant.sync(create()).unwrap();

    let compare = |query: &Query, reference: &mut Engine, variant: &mut Engine| {
        let run = |engine: &mut Engine| {
            let mut candidates = QueryDiagnostics::default();
            let (results, _) = engine
                .query_experiment(query, 0.81, Some(&mut candidates))
                .unwrap();
            (
                results,
                candidates
                    .semantic_neighbors
                    .into_iter()
                    .map(|candidate| candidate.locations)
                    .collect::<Vec<_>>(),
            )
        };
        let expected = run(reference);
        let actual = run(variant);
        assert_eq!(expected.1, actual.1);
        assert_eq!(
            serde_json::to_value(&expected.0).unwrap(),
            serde_json::to_value(&actual.0).unwrap()
        );
        expected
    };
    let mut query = question("anything");
    assert_eq!(compare(&query, &mut reference, &mut variant).1.len(), 50);
    query.require.push("allowed".into());
    let (results, neighbors) = compare(&query, &mut reference, &mut variant);
    assert_eq!(neighbors.len(), 2);
    assert_eq!(results[0].locations.len(), 2);

    let changed = || {
        [
            source("moved", "Příliš drahý allowed."),
            source("fresh", "New evidence."),
        ]
    };
    reference.sync(changed()).unwrap();
    variant.sync(changed()).unwrap();
    assert!(matches!(
        Engine::open(&path, config(), Box::<Controlled>::default()),
        Err(EngineError::InvalidIndex("vector search backend differs"))
    ));
    drop(variant);
    let mut variant = open_vec();
    query.require.clear();
    assert_eq!(compare(&query, &mut reference, &mut variant).1.len(), 2);
    Engine::rebuild_with_search(
        &path,
        config(),
        Box::<Controlled>::default(),
        changed(),
        VectorSearch::SqliteVec,
    )
    .unwrap();
    // Rebuild can assign new passage IDs; compare alongside a fresh reference.
    let mut reference = open(&dir.path().join("rebuilt-reference.sqlite"));
    reference.sync(changed()).unwrap();
    assert_eq!(compare(&query, &mut reference, &mut variant).1.len(), 2);
}

#[test]
fn hints_promote_semantic_matches_and_inference_failure_differs_from_abstention() {
    let dir = tempdir().unwrap();
    let mut engine = open(&dir.path().join("notes.sqlite"));
    assert!(matches!(
        engine.query(&question("broken inference")),
        Err(EngineError::Inference(_))
    ));
    engine
        .sync([
            source("first", "Přešli jsme na Hetzner."),
            source("second", "AWS byl příliš drahý."),
            source("weak", "LOW unrelated shared shared shared."),
            source("identifier", "The code is needle42."),
        ])
        .unwrap();
    let mut query = question("Why change hosting?");
    query.hints.push("AWS".into());
    let results = engine.query(&query).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].text, "AWS byl příliš drahý.");
    assert_eq!(results[1].text, "Přešli jsme na Hetzner.");
    assert!(
        engine
            .query(&question("unanswerable astronomy"))
            .unwrap()
            .is_empty()
    );
    let mut repeated = question("shared astronomy");
    repeated.require.push("LOW".into());
    assert!(engine.query(&repeated).unwrap().is_empty());
    let mut hint_only = question("unanswerable astronomy");
    hint_only.hints.push("shared".into());
    assert!(engine.query(&hint_only).unwrap().is_empty());

    let mut query = question("locate needle42 for diagnostics");
    query.exclude.push("drahý".into());
    query.limit = 1;
    let results = engine.query(&query).unwrap();
    assert_eq!(results[0].text, "The code is needle42.");
    let mut query = question("broken inference");
    query.limit = 0;
    assert!(matches!(
        engine.query(&query),
        Err(EngineError::Inference(_))
    ));
}

#[test]
fn interruption_keeps_completed_files_and_rolls_back_the_whole_in_progress_file() {
    const CHILD_PATH: &str = "NQT_TEST_INTERRUPTION_PATH";
    let mut update: String = (0..19)
        .map(|section| format!("# Heading {section}\n\nNew section number {section}.\n\n"))
        .collect();
    update.push_str("# Last\n\nINTERRUPT here.\n");
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let mut engine = Engine::open(
            Path::new(&path),
            config(),
            Box::new(Controlled {
                exit_at: Some("INTERRUPT"),
                ..Controlled::default()
            }),
        )
        .unwrap();
        engine
            .sync([
                source("done", "Fully completed."),
                source("journal", &update),
            ])
            .unwrap();
        panic!("child should exit before finishing the journal");
    }

    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    open(&path)
        .sync([
            source("journal", "Original journal"),
            source("unseen", "Preserve unseen"),
        ])
        .unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::interruption_keeps_completed_files_and_rolls_back_the_whole_in_progress_file",
        ])
        .env(CHILD_PATH, &path)
        .output()
        .unwrap();
    assert_eq!(
        child.status.code(),
        Some(86),
        "{}\n{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr),
    );

    let mut engine = open(&path);
    let results = engine.query(&question("anything")).unwrap();
    assert_eq!(results.len(), 3);
    assert!(
        results
            .iter()
            .any(|result| result.text == "Original journal")
    );
    assert!(
        results
            .iter()
            .any(|result| result.text == "Preserve unseen")
    );
    assert!(
        results
            .iter()
            .any(|result| result.text == "Fully completed.")
    );

    let report = engine
        .sync([
            source("done", "Fully completed."),
            source("journal", &update),
        ])
        .unwrap();
    assert_eq!(
        (
            report.unchanged,
            report.embedded,
            report.reused,
            report.deleted
        ),
        (1, 20, 0, 1)
    );
}

#[test]
fn rebuild_serves_the_old_index_until_a_complete_stage_is_published() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let mut old = open(&path);
    old.sync([source("old", "Old evidence")]).unwrap();
    let mut new_config = config();
    new_config.chunking += 1;
    assert!(matches!(
        Engine::open(&path, new_config.clone(), Box::<Controlled>::default()),
        Err(EngineError::ConfigMismatch { .. })
    ));

    let failed = Engine::rebuild(
        &path,
        new_config.clone(),
        Box::<Controlled>::default(),
        [
            source("new", "New evidence"),
            SourceEvent::Incomplete("unreadable".into()),
        ],
    )
    .unwrap();
    assert_eq!(failed.issues, ["unreadable"]);
    assert_eq!(Engine::read_config(&path).unwrap(), config());
    assert_eq!(
        old.query(&question("evidence")).unwrap()[0].text,
        "Old evidence"
    );

    let events = iter::once(source("new", "New evidence")).chain(iter::from_fn(|| {
        assert_eq!(Engine::read_config(&path).unwrap(), config());
        let mut reader = open(&path);
        assert_eq!(
            reader.query(&question("evidence")).unwrap()[0].text,
            "Old evidence"
        );
        None
    }));
    Engine::rebuild(
        &path,
        new_config.clone(),
        Box::<Controlled>::default(),
        events,
    )
    .unwrap();
    assert_eq!(Engine::read_config(&path).unwrap(), new_config);
    assert!(matches!(
        old.query(&question("evidence")),
        Err(EngineError::ConfigMismatch { .. })
    ));
    assert!(matches!(
        old.sync([]),
        Err(EngineError::ConfigMismatch { .. })
    ));
    let mut new = Engine::open(&path, new_config, Box::<Controlled>::default()).unwrap();
    let results = new.query(&question("evidence")).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text, "New evidence");
}

#[test]
fn a_publish_failure_leaves_the_previous_index_readable() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let mut old = open(&path);
    old.sync([source("old", "Old evidence")]).unwrap();
    drop(old);

    // Force a journal mode the engine refuses to replace.
    let external = rusqlite::Connection::open(&path).unwrap();
    let mode: String = external
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let mut updated = config();
    updated.chunking += 1;
    assert!(
        Engine::rebuild(
            &path,
            updated,
            Box::<Controlled>::default(),
            [source("new", "New evidence")],
        )
        .is_err()
    );
    assert_eq!(Engine::read_config(&path).unwrap(), config());
    assert_eq!(
        open(&path).query(&question("evidence")).unwrap()[0].text,
        "Old evidence"
    );
}

#[test]
fn a_busy_publish_keeps_the_completed_stage_for_the_next_rebuild() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    open(&path).sync([source("old", "Old evidence")]).unwrap();
    let mut updated = config();
    updated.chunking += 1;

    // Hold a read transaction so the backup cannot finish within the busy timeout.
    let blocker = rusqlite::Connection::open(&path).unwrap();
    blocker
        .execute_batch("PRAGMA busy_timeout = 0; BEGIN; SELECT id FROM sources LIMIT 1;")
        .unwrap();
    assert!(matches!(
        Engine::rebuild(
            &path,
            updated.clone(),
            Box::<Controlled>::default(),
            [source("new", "New evidence")],
        ),
        Err(EngineError::PublishBusy)
    ));
    assert!(crate::store::stage_path(&path).try_exists().unwrap());
    assert_eq!(Engine::read_config(&path).unwrap(), config());
    drop(blocker);

    // The retry publishes the saved stage instead of re-embedding: zero changes, zero inference.
    let report = Engine::rebuild(&path, updated.clone(), Box::<Controlled>::default(), []).unwrap();
    assert_eq!((report.seen, report.embedded), (0, 0));
    assert!(!crate::store::stage_path(&path).try_exists().unwrap());
    assert_eq!(Engine::read_config(&path).unwrap(), updated.clone());
    assert_eq!(
        Engine::open(&path, updated, Box::<Controlled>::default())
            .unwrap()
            .query(&question("evidence"))
            .unwrap()[0]
            .text,
        "New evidence"
    );
}

#[test]
fn rebuild_does_not_replace_a_database_that_does_not_belong_to_nqt() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("unrelated.sqlite");
    let database = rusqlite::Connection::open(&path).unwrap();
    database
        .execute_batch(
            "CREATE TABLE unrelated (value TEXT); INSERT INTO unrelated VALUES ('keep');",
        )
        .unwrap();
    assert!(matches!(
        Engine::rebuild(&path, config(), Box::<Controlled>::default(), []),
        Err(EngineError::InvalidIndex(_))
    ));
    let value: String = database
        .query_row("SELECT value FROM unrelated", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, "keep");
}

#[test]
fn rebuild_can_replace_an_nqt_database_with_an_incompatible_schema_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    drop(open(&path));
    let database = rusqlite::Connection::open(&path).unwrap();
    database.pragma_update(None, "user_version", 999).unwrap();
    drop(database);
    assert!(matches!(
        Engine::read_config(&path),
        Err(EngineError::InvalidIndex(_))
    ));

    Engine::rebuild(
        &path,
        config(),
        Box::<Controlled>::default(),
        [source("note", "Evidence")],
    )
    .unwrap();
    let results = open(&path).query(&question("evidence")).unwrap();
    assert_eq!(results[0].text, "Evidence");
}

#[test]
fn query_rechecks_compatibility_after_inference_if_rebuild_published_in_the_meantime() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let mut old = open(&path);
    old.sync([source("old", "Old evidence")]).unwrap();
    let stage_path = path.clone();
    let mut new_config = config();
    new_config.chunking += 1;
    let mut reader = Engine::open(
        &path,
        config(),
        Box::new(Controlled {
            before_query: Some(Box::new(move || {
                Engine::rebuild(
                    &stage_path,
                    new_config,
                    Box::<Controlled>::default(),
                    [source("new", "New evidence")],
                )
                .unwrap();
            })),
            ..Controlled::default()
        }),
    )
    .unwrap();
    assert!(matches!(
        reader.query(&question("evidence")),
        Err(EngineError::ConfigMismatch { .. })
    ));
}

#[test]
fn initial_rebuild_publishes_only_a_complete_index_and_queries_report_cold_start() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let report = Engine::rebuild(
        &path,
        config(),
        Box::<Controlled>::default(),
        [SourceEvent::Incomplete("unreadable".into())],
    )
    .unwrap();
    assert_eq!(report.issues.len(), 1);
    assert!(!path.exists());
    Engine::rebuild(
        &path,
        config(),
        Box::<Controlled>::default(),
        [source("note", "Evidence")],
    )
    .unwrap();
    let mut engine = open(&path);
    let (results, cold) = engine.query_timed(&question("evidence")).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(cold.model_initialization_ms, 7);
    let (_, warm) = engine.query_timed(&question("evidence")).unwrap();
    assert_eq!(warm.model_initialization_ms, 0);
}
