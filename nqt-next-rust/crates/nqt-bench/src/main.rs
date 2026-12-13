mod dataset;
mod fixtures;

use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use nqt_core::{
    Location, Query, SearchResult, SourceEvent,
    dataset::validate_results,
    evaluation::{CaseScore, EARLY_CUTOFF, score_case},
};
use nqt_local::{
    Engine,
    model::{CandleEmbedder, reference_config},
};
use serde::Serialize;
use serde_json::{Value, json};

const USAGE: &str = "Usage: nqt-bench <local-model-assets-directory> [workers; default 2]";

#[derive(Serialize)]
struct CaseRun {
    id: String,
    slice: String,
    query: Query,
    judgments: Vec<Location>,
    elapsed_ms: f64,
    stages: Value,
    results: Vec<SearchResult>,
    score: CaseScore,
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let assets = args.next().context(USAGE)?;
    if assets == "--help" || assets == "-h" {
        println!("{USAGE}");
        return Ok(());
    }
    let workers = args
        .next()
        .map(|value| {
            value
                .to_str()
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|&workers| workers > 0)
                .context("workers must be a positive integer")
        })
        .transpose()?
        .unwrap_or(2);
    ensure!(args.next().is_none(), "{USAGE}");
    let report = run(Path::new(&assets), workers)?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}

fn run(assets: &Path, workers: usize) -> Result<Value> {
    let start = Instant::now();
    let fixture_dir = tempfile::tempdir()?;
    let dataset = fixtures::load(fixture_dir.path())?;
    let fixture_load_ms = elapsed_ms(start);
    let sources = &dataset.sources;
    let source_events = || {
        sources
            .values()
            .map(|entry| SourceEvent::Source(entry.source.clone()))
    };

    let temp_dir = tempfile::tempdir()?;
    let index = temp_dir.path().join("bench.sqlite");
    let config = reference_config();
    let open_engine = || {
        Engine::open(
            &index,
            config.clone(),
            Box::new(CandleEmbedder::new(PathBuf::from(assets), workers)),
        )
    };
    let start = Instant::now();
    let mut engine = open_engine()?;
    let fresh_open_ms = elapsed_ms(start);
    let start = Instant::now();
    let full_sync = engine.sync(source_events()).context("full fixture sync")?;
    let full_sync_ms = elapsed_ms(start);
    ensure!(
        full_sync.issues.is_empty(),
        "full fixture sync: {:?}",
        full_sync.issues
    );

    let start = Instant::now();
    let mut cold_engine = open_engine()?;
    let existing_open_ms = elapsed_ms(start);
    let start = Instant::now();
    let unchanged_sync = cold_engine
        .sync(source_events())
        .context("unchanged fixture sync")?;
    let unchanged_sync_ms = elapsed_ms(start);
    ensure!(
        unchanged_sync.issues.is_empty(),
        "unchanged fixture sync: {:?}",
        unchanged_sync.issues
    );
    drop(cold_engine);

    let mut runs = Vec::with_capacity(dataset.cases.len());
    for case in &dataset.cases {
        let start = Instant::now();
        let (results, stages) = engine
            .query_timed(&case.query)
            .with_context(|| format!("query {}", case.id))?;
        let elapsed_ms = elapsed_ms(start);
        validate_results(&results, sources).with_context(|| format!("query {}", case.id))?;
        let score = score_case(&case.locations(), &results);
        runs.push(CaseRun {
            id: case.id.clone(),
            slice: case.slice.clone(),
            query: case.query.clone(),
            judgments: case.locations(),
            elapsed_ms,
            stages: json!({
                "model_initialization_ms": stages.model_initialization_ms,
                "embedding_ms": stages.embedding_ms,
                "semantic_ms": stages.semantic_ms,
                "lexical_ms": stages.lexical_ms,
                "ranking_ms": stages.ranking_ms,
            }),
            results,
            score,
        });
    }
    drop(engine);

    Ok(json!({
        "fixture": dataset.manifest.name,
        "reference_index_config": config,
        "backend": "Candle CPU f32",
        "workers": workers,
        "target": {"arch": env::consts::ARCH, "os": env::consts::OS},
        "debug_assertions": cfg!(debug_assertions),
        "corpus": {
            "sources": sources.len(),
            "source_bytes": sources.values().map(|entry| entry.source.text.len()).sum::<usize>(),
            "source_words_whitespace_split": sources.values().map(|entry| entry.source.text.split_whitespace().count()).sum::<usize>(),
            "chunks_including_duplicates": full_sync.embedded + full_sync.reused,
            "unique_vectors": full_sync.embedded,
            "index_bytes": fs::metadata(&index)?.len(),
        },
        "fixture_load_ms": fixture_load_ms,
        "fresh_index_open_ms": fresh_open_ms,
        "existing_index_open_ms": existing_open_ms,
        "full_sync": {"elapsed_ms": full_sync_ms, "stages_and_counts": full_sync},
        "unchanged_sync": {"elapsed_ms": unchanged_sync_ms, "stages_and_counts": unchanged_sync},
        "warm_query_ms": latency_summary(&runs),
        "scoring": {
            "offset_unit": "UTF-8 bytes",
            "rank_hit_rule": "positive overlap with a judged span in the same source revision",
            "early_cutoff": EARLY_CUTOFF,
            "early_missing_ranks": "count as misses",
            "span_recall": "share of distinct judged source ranges hit",
            "passage_precision": "share of returned bytes overlapping judged spans; undefined without returned bytes",
            "duplicates": "coverage counts each source byte once; precision unions relative offsets across locations; only the first matching rank for identical text earns rank and precision credit",
        },
        "quality": quality_summary(&runs),
        "cases": runs,
    }))
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn latency_summary(runs: &[CaseRun]) -> Value {
    let mut times: Vec<_> = runs.iter().map(|run| run.elapsed_ms).collect();
    times.sort_unstable_by(f64::total_cmp);
    let percentile = |percentage: usize| {
        let rank = (times.len() * percentage).div_ceil(100);
        rank.checked_sub(1).map(|index| times[index])
    };
    json!({
        "samples": times.len(),
        "sampling": "one query per case on the same engine used for full sync",
        "min": times.first(),
        "median_nearest_rank": percentile(50),
        "p95_nearest_rank": percentile(95),
        "max": times.last(),
    })
}

fn quality_summary(runs: &[CaseRun]) -> Value {
    let answerable: Vec<_> = runs
        .iter()
        .filter(|run| !run.judgments.is_empty())
        .collect();
    let answerable_mean = |metric: fn(&CaseScore) -> f64| {
        let total: f64 = answerable.iter().map(|run| metric(&run.score)).sum();
        (!answerable.is_empty()).then(|| total / answerable.len() as f64)
    };
    let mut cases_by_slice = BTreeMap::new();
    for run in runs {
        *cases_by_slice.entry(run.slice.as_str()).or_insert(0) += 1;
    }
    let relevant_bytes: usize = answerable
        .iter()
        .flat_map(|run| &run.score.relevant_returned_bytes_by_rank)
        .sum();
    let returned_bytes: usize = answerable.iter().map(|run| run.score.returned_bytes).sum();
    let missed: Vec<_> = answerable
        .iter()
        .filter(|run| run.score.first_relevant_rank.is_none())
        .map(|run| &run.id)
        .collect();
    let false_abstentions: Vec<_> = answerable
        .iter()
        .filter(|run| run.score.false_abstention)
        .map(|run| &run.id)
        .collect();
    let false_positives: Vec<_> = runs
        .iter()
        .filter(|run| run.score.false_positive)
        .map(|run| &run.id)
        .collect();
    let unanswerable_cases = runs.len() - answerable.len();
    json!({
        "answerable_cases": answerable.len(),
        "unanswerable_cases": unanswerable_cases,
        "cases_by_slice": cases_by_slice,
        "mean_answer_coverage": answerable_mean(|score| score.answer_coverage.unwrap_or_default()),
        "byte_weighted_passage_precision_answerable": (returned_bytes > 0).then(|| relevant_bytes as f64 / returned_bytes as f64),
        "mean_span_recall": answerable_mean(|score| score.span_recall.unwrap_or_default()),
        "mean_precision_at_3": answerable_mean(|score| score.precision_at_3),
        "mean_reciprocal_rank": answerable_mean(|score| score.reciprocal_rank),
        "missed_answerable_count": missed.len(),
        "missed_answerable_cases": missed,
        "false_abstention_count": false_abstentions.len(),
        "false_abstention_cases": false_abstentions,
        "false_positive_count": false_positives.len(),
        "false_positive_cases": false_positives,
        "correct_abstention_count": unanswerable_cases - false_positives.len(),
    })
}
