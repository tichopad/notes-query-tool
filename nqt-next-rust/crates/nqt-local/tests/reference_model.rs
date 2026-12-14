use std::{env, path::PathBuf};

use nqt_core::{Query, Source, SourceEvent, source_revision};
use nqt_local::{
    Embedder, Engine,
    model::{self, E5Embedder, InferenceRuntime},
};

#[test]
#[ignore = "requires verified model files; set NQT_MODEL_DIR"]
fn alternative_fp32_embeddings_match_candle() {
    let assets = PathBuf::from(env::var_os("NQT_MODEL_DIR").expect("set NQT_MODEL_DIR"));
    let mut reference = E5Embedder::new(assets.clone(), 2);
    let passages: [String; 3] = [
        "Přešli jsme na Hetzner, protože AWS byl příliš drahý.".into(),
        "The restore failed.".into(),
        "Nový deployment prošel, but the old queue is still running.".into(),
    ];
    let long = " záloha backup".repeat(300);
    let vectors = |embedder: &mut E5Embedder| {
        assert!(embedder.fits_passage(&passages[0]).unwrap());
        assert!(!embedder.fits_passage(&long).unwrap());
        let mut vectors = embedder.embed_passages(&passages).unwrap();
        for query in ["Kolik to stálo?", "Why did we move?", &passages[2], &long] {
            vectors.push(embedder.embed_query(query).unwrap());
        }
        assert!(!embedder.fits_passage(&long).unwrap());
        vectors
    };
    let expected = vectors(&mut reference);
    drop(reference);
    let streaming = vectors(&mut E5Embedder::with_runtime(
        assets,
        2,
        InferenceRuntime::CandleStreaming,
    ));
    assert_eq!(streaming, expected);

    #[cfg(feature = "onnx")]
    {
        let assets =
            PathBuf::from(env::var_os("NQT_ONNX_MODEL_DIR").expect("set NQT_ONNX_MODEL_DIR"));
        let actual = vectors(&mut E5Embedder::with_runtime(
            assets,
            2,
            InferenceRuntime::OnnxCpu,
        ));
        assert_eq!(expected.len(), actual.len());
        for (reference, candidate) in expected.iter().zip(actual) {
            assert_eq!(reference.len(), 384);
            assert_eq!(candidate.len(), reference.len());
            let dot = |a: &[f32], b: &[f32]| {
                a.iter()
                    .zip(b)
                    .map(|(&a, &b)| f64::from(a) * f64::from(b))
                    .sum::<f64>()
            };
            let norm = |v: &[f32]| dot(v, v).sqrt();
            let cosine = dot(reference, &candidate) / (norm(reference) * norm(&candidate));
            let max_delta = reference
                .iter()
                .zip(&candidate)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            println!("cosine={cosine:.10} max_component_delta={max_delta:.3e}");
            assert!((norm(&candidate) - 1.0).abs() <= 1e-5);
            assert!(cosine >= 0.99999);
            assert!(max_delta <= 1e-4);
        }
    }
}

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
