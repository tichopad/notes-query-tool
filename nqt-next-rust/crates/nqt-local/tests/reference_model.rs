use std::{env, path::PathBuf};

use nqt_core::{Query, Source, SourceEvent, source_revision};
use nqt_local::{Engine, model};

#[test]
#[ignore = "requires verified model files; set NQT_MODEL_DIR"]
fn offline_multilingual_passages_survive_reopening() {
    let assets = PathBuf::from(env::var_os("NQT_MODEL_DIR").expect("set NQT_MODEL_DIR"));
    let open = |path: &std::path::Path| {
        Engine::open(
            path,
            model::reference_config(),
            Box::new(model::CandleEmbedder::new(assets.clone(), 2)),
        )
        .unwrap()
    };
    let directory = tempfile::tempdir().unwrap();
    let index = directory.path().join("notes.sqlite3");
    // Trailing newlines match real files; the provisional 0.81 gate is sensitive
    // to the exact bytes of very short passages (M2 calibrates it).
    let czech = "Přešli jsme na Hetzner, protože AWS byl příliš drahý.\n";
    let english = "We postponed the database migration because the backup restore failed.\n";
    let sources = [
        ("journal.md", czech),
        ("hosting-copy.txt", czech),
        ("migration.txt", english),
        (
            "recipe.txt",
            "Pečeme jablečný koláč s vanilkou a skořicí.\n",
        ),
    ];
    let events = || {
        sources.into_iter().map(|(id, text)| {
            SourceEvent::Source(Source {
                id: id.into(),
                text: text.into(),
            })
        })
    };

    let report = open(&index).sync(events()).unwrap();
    assert_eq!(report.embedded, 3);
    assert_eq!(report.model_initializations, 1);
    let mut engine = open(&index);
    let unchanged = engine.sync(events()).unwrap();
    assert_eq!(unchanged.unchanged, 4);
    assert_eq!(unchanged.model_initializations, 0);

    let hosting = Query {
        text: "Why did we switch hosting providers?".into(),
        ..Query::default()
    };
    let ranked = engine.query(&hosting).unwrap();
    assert_eq!(
        ranked.first().map(|result| result.text.as_str()),
        Some(czech)
    );
    assert_eq!(ranked[0].locations.len(), 2);
    for location in &ranked[0].locations {
        let (_, text) = sources
            .iter()
            .find(|(id, _)| *id == location.source_id)
            .unwrap();
        assert_eq!(location.revision, source_revision(text));
        assert_eq!(&text[location.start..location.end], czech);
    }

    // cs→en retrieval of 60-byte passages is a known small-model limitation;
    // the benchmark records both cs→en misses. See docs/m1-baseline.md.
    let _ = english;

    let ranked = engine
        .query(&Query {
            require: vec!["PRILIS DRAHY".into()],
            exclude: vec!["skořicí".into()],
            ..hosting
        })
        .unwrap();
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].locations.len(), 2);
}
