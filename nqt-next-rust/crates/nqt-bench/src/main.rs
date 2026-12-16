mod controlled;
mod dataset;
mod fixtures;
mod passages;

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, bail, ensure};
use nqt_core::{
    ChunkVariant, Fusion, IndexConfig, Location, Query, SearchResult, SourceEvent, SyncReport,
    dataset::{Case, CaseSet, DatasetSource, LoadedDataset, load_dataset, validate_results},
    evaluation::{CaseScore, EARLY_CUTOFF, JudgedSpan, normalized_discounted_gain, score_case},
};
use nqt_local::{
    Embedder, Engine, ExperimentOptions, IndexCounts, LexicalAdmission, MIN_CANDIDATES,
    QueryDiagnostics, VectorSearch, min_cosine,
    model::{InferenceRuntime, PinnedEmbedder},
    parse_min_cosine,
};
use serde_json::{Value, json};

const USAGE: &str = "Usage: nqt-bench <local-model-assets-directory> [workers; default 2] \
[--dataset <directory>] [--set all|calibration|held-out] [--redact] [--controlled-embedder] \
[--min-cosine <0..1>] [--sweep-cosine <0..1,...>] [--vector-search rust|sqlite-vec] [--runtime <name>] [--diagnostics] \
[--passages reference|tokens-256|tokens-128|overlap|no-headings|sentences] \
[--fusion rrf-equal|rrf-semantic-2x|semantic-first] \
[--lexical-admission evidence|idf --lexical-idf-min <f64>] \
[--create-index <new-directory> | --reuse-index <directory>] [--out <file>]";

fn print_help() {
    println!("{USAGE}");
    println!();
    println!("Benchmark retrieval quality and cost against the embedded M1 handcrafted");
    println!("fixture, or a dataset directory holding corpus/, manifest.json and cases.json.");
    println!();
    println!("  --dataset <directory>  Benchmark this dataset instead of the embedded fixture.");
    println!("  --set <set>            Run only cases in one set: all (default), calibration or");
    println!("                         held-out. Datasets without set labels support only all.");
    println!("  --redact               Replace queries, passages, judgments, source paths,");
    println!("                         case ids, slice labels and the dataset name with");
    println!("                         stable placeholders, so the report is shareable.");
    println!("  --controlled-embedder  Replace the pinned model with a deterministic SHA-256");
    println!("                         embedder for model-free scale runs (no quality claims,");
    println!("                         docs/m2-measurements.md). The assets directory and");
    println!("                         workers are accepted and unused. When the dataset has");
    println!("                         mutations.json, this mode also times a mutation re-sync");
    println!("                         and an explicit rebuild against the planned edits.");
    println!(
        "  --min-cosine <value>   Override the gate for this benchmark (ahead of the environment)."
    );
    println!(
        "  --sweep-cosine <list>  Also score comma-separated gates on the retained calibration engine."
    );
    println!(
        "  --vector-search <name> rust (default), or sqlite-vec with the sqlite-vec Cargo feature."
    );
    println!("  --runtime <name>      candle-streaming (default), candle, onnx-cpu, or onnx-auto.");
    println!(
        "                        WS3 CPU variants: onnx-small-int8, onnx-base, onnx-base-int8."
    );
    println!("                        EmbeddingGemma: onnx-gemma, onnx-gemma-q4.");
    println!("  --passages <arm>      Compare a WS4 chunking or sentence-extraction experiment.");
    println!("  --fusion <name>       Compare a WS5 fusion arm: rrf-equal (default),");
    println!("                        rrf-semantic-2x or semantic-first.");
    println!("  --lexical-admission <name>");
    println!("                        Compare a WS5 admission arm: evidence (default) or idf.");
    println!("  --lexical-idf-min <f64>");
    println!("                        IDF sum threshold required by --lexical-admission idf.");
    println!(
        "  --diagnostics          Include semantic ranks before admission and admitted lexical ranks."
    );
    println!(
        "  --create-index <dir>   Save a fresh index in a new directory; skip planned mutations."
    );
    println!("  --reuse-index <dir>    Evaluate an existing compatible index without syncing.");
    println!("  --out <file>           Also write the full JSON report to <file>; stdout then");
    println!("                         shows a short summary instead.");
}

/// Which cases to run, selected by the `--set` flag.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SetFilter {
    All,
    Calibration,
    HeldOut,
}

impl SetFilter {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "all" => Ok(Self::All),
            "calibration" => Ok(Self::Calibration),
            "held-out" => Ok(Self::HeldOut),
            other => bail!("unknown --set {other:?}; expected all, calibration or held-out"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Calibration => "calibration",
            Self::HeldOut => "held-out",
        }
    }

    fn matches(self, set: Option<CaseSet>) -> bool {
        match self {
            Self::All => true,
            Self::Calibration => set == Some(CaseSet::Calibration),
            Self::HeldOut => set == Some(CaseSet::HeldOut),
        }
    }
}

fn set_label(set: Option<CaseSet>) -> &'static str {
    match set {
        Some(CaseSet::Calibration) => "calibration",
        Some(CaseSet::HeldOut) => "held-out",
        None => "unlabeled",
    }
}

#[derive(Debug)]
struct Args {
    assets: PathBuf,
    workers: usize,
    dataset: Option<PathBuf>,
    set: SetFilter,
    redact: bool,
    controlled: bool,
    out: Option<PathBuf>,
    index: IndexMode,
    min_cosine: Option<f64>,
    sweep_cosine: Vec<f64>,
    diagnostics: bool,
    vector_search: VectorSearch,
    runtime: InferenceRuntime,
    chunk_variant: ChunkVariant,
    sentences: bool,
    fusion: Fusion,
    lexical_admission: LexicalAdmission,
}

#[derive(Debug, Default)]
enum IndexMode {
    #[default]
    Temporary,
    Create(PathBuf),
    Reuse(PathBuf),
}

#[derive(Debug)]
enum Parsed {
    Help,
    Run(Args),
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Parsed> {
    let mut iter = args.into_iter();
    let mut positionals = Vec::new();
    let mut dataset = None;
    let mut set = SetFilter::All;
    let mut redact = false;
    let mut controlled = false;
    let mut out = None;
    let mut index = IndexMode::Temporary;
    let mut min_cosine = None;
    let mut sweep_cosine = Vec::new();
    let mut diagnostics = false;
    let mut vector_search = VectorSearch::Rust;
    let mut runtime = None;
    let mut chunk_variant = ChunkVariant::Reference;
    let mut sentences = false;
    let mut fusion = Fusion::default();
    let mut lexical_admission = None;
    let mut lexical_idf_min = None;
    while let Some(arg) = iter.next() {
        let Some(text) = arg.to_str() else {
            // Paths may be non-UTF-8; only flags need text.
            positionals.push(arg);
            continue;
        };
        match text {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--redact" => redact = true,
            "--controlled-embedder" => controlled = true,
            "--diagnostics" => diagnostics = true,
            "--passages" => {
                let value = value_of(&mut iter, "--passages")?;
                sentences = value == "sentences";
                chunk_variant = match value.to_str() {
                    Some("reference" | "sentences") => ChunkVariant::Reference,
                    Some("tokens-256") => ChunkVariant::Tokens256,
                    Some("tokens-128") => ChunkVariant::Tokens128,
                    Some("overlap") => ChunkVariant::Overlap,
                    Some("no-headings") => ChunkVariant::NoHeadings,
                    _ => bail!("unknown --passages arm; {USAGE}"),
                };
            }
            "--runtime" => {
                let value = value_of(&mut iter, "--runtime")?;
                let value = value.to_str().context("--runtime needs a UTF-8 value")?;
                runtime = Some(value.parse().map_err(anyhow::Error::msg)?);
            }
            "--fusion" => {
                let value = value_of(&mut iter, "--fusion")?;
                let value = value.to_str().context("--fusion needs a UTF-8 value")?;
                fusion = Fusion::parse(value)
                    .with_context(|| format!("unknown --fusion {value:?}; {USAGE}"))?;
            }
            "--lexical-admission" => {
                let value = value_of(&mut iter, "--lexical-admission")?;
                let value = value
                    .to_str()
                    .context("--lexical-admission needs a UTF-8 value")?;
                lexical_admission = Some(match value {
                    "evidence" => LexicalAdmission::Evidence,
                    "idf" => LexicalAdmission::Idf(f64::NAN),
                    _ => bail!("unknown --lexical-admission {value:?}; {USAGE}"),
                });
            }
            "--lexical-idf-min" => {
                let value = value_of(&mut iter, "--lexical-idf-min")?;
                let value = value
                    .to_str()
                    .context("--lexical-idf-min needs a UTF-8 value")?;
                lexical_idf_min = Some(value.trim().parse::<f64>().map_err(|_| {
                    anyhow::Error::msg(format!(
                        "--lexical-idf-min {value:?} does not parse as a number"
                    ))
                })?);
            }
            "--min-cosine" => {
                let value = value_of(&mut iter, "--min-cosine")?;
                let value = value.to_str().context("--min-cosine needs a UTF-8 value")?;
                min_cosine = Some(parse_min_cosine(value).map_err(anyhow::Error::msg)?);
            }
            "--sweep-cosine" => {
                let value = value_of(&mut iter, "--sweep-cosine")?;
                let value = value
                    .to_str()
                    .context("--sweep-cosine needs a UTF-8 value")?;
                for gate in value.split(',') {
                    sweep_cosine.push(parse_min_cosine(gate).map_err(anyhow::Error::msg)?);
                }
            }
            "--vector-search" => {
                let value = value_of(&mut iter, "--vector-search")?;
                vector_search = match value.to_str() {
                    Some("rust") => VectorSearch::Rust,
                    #[cfg(feature = "sqlite-vec")]
                    Some("sqlite-vec") => VectorSearch::SqliteVec,
                    #[cfg(not(feature = "sqlite-vec"))]
                    Some("sqlite-vec") => bail!("sqlite-vec requires the sqlite-vec Cargo feature"),
                    _ => bail!("unknown --vector-search; expected rust or sqlite-vec"),
                };
            }
            "--create-index" | "--reuse-index" => {
                ensure!(
                    matches!(index, IndexMode::Temporary),
                    "choose one index mode"
                );
                let path = value_of(&mut iter, text)?.into();
                index = if text == "--create-index" {
                    IndexMode::Create(path)
                } else {
                    IndexMode::Reuse(path)
                };
            }
            "--dataset" => dataset = Some(value_of(&mut iter, "--dataset")?.into()),
            "--set" => {
                let value = value_of(&mut iter, "--set")?;
                let value = value.to_str().context("--set needs a UTF-8 value")?;
                set = SetFilter::parse(value)?;
            }
            "--out" => out = Some(value_of(&mut iter, "--out")?.into()),
            other if other.starts_with('-') && other.len() > 1 => {
                bail!("unknown argument {other}; {USAGE}")
            }
            _ => positionals.push(arg),
        }
    }
    let mut values = positionals.into_iter();
    let assets = values.next().context(USAGE)?;
    let workers = match values.next() {
        Some(value) => value
            .to_str()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|&workers| workers > 0)
            .context("workers must be a positive integer")?,
        None => 2,
    };
    ensure!(values.next().is_none(), "{USAGE}");
    ensure!(
        sweep_cosine.is_empty() || set == SetFilter::Calibration,
        "--sweep-cosine requires --set calibration"
    );
    ensure!(
        !controlled || runtime.is_none(),
        "--runtime cannot be combined with --controlled-embedder"
    );
    ensure!(
        !controlled || chunk_variant.is_reference() && !sentences,
        "--passages experiments require a real embedder"
    );
    let lexical_admission = match (lexical_admission, lexical_idf_min) {
        (Some(LexicalAdmission::Idf(_)), Some(min)) => {
            LexicalAdmission::idf(min).map_err(anyhow::Error::msg)?
        }
        (Some(LexicalAdmission::Idf(_)), None) => {
            bail!("--lexical-admission idf requires --lexical-idf-min")
        }
        (Some(LexicalAdmission::Evidence), Some(_)) => {
            bail!("--lexical-idf-min requires --lexical-admission idf")
        }
        (Some(LexicalAdmission::Evidence), None) => LexicalAdmission::Evidence,
        (None, Some(_)) => bail!("--lexical-idf-min requires --lexical-admission idf"),
        (None, None) => LexicalAdmission::Evidence,
    };
    Ok(Parsed::Run(Args {
        assets: assets.into(),
        workers,
        dataset,
        set,
        redact,
        controlled,
        out,
        index,
        min_cosine,
        sweep_cosine,
        diagnostics,
        vector_search,
        runtime: runtime.unwrap_or_default(),
        chunk_variant,
        sentences,
        fusion,
        lexical_admission,
    }))
}

fn value_of(iter: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString> {
    iter.next()
        .with_context(|| format!("{flag} needs a value; {USAGE}"))
}

#[derive(Clone, Debug)]
struct CaseRun {
    id: String,
    slice: String,
    set: Option<CaseSet>,
    query: Query,
    judgments: Vec<JudgedSpan>,
    elapsed_ms: f64,
    stages: Value,
    results: Vec<SearchResult>,
    score: CaseScore,
    candidates: Option<Value>,
}

/// Indexing and query timings and counts for one invocation.
struct Measurements {
    fixture_load_ms: f64,
    fresh_open_ms: f64,
    existing_open_ms: f64,
    full_sync_ms: f64,
    full_sync: SyncReport,
    /// Index size right after the first full sync, before any other stage.
    index_bytes_after_full_sync: u64,
    unchanged_sync_ms: f64,
    unchanged_sync: SyncReport,
    /// Final index size, after any mutation and rebuild stages.
    index_bytes: u64,
    /// Mutation re-sync plus explicit rebuild, rehearsed in memory. Present
    /// only for controlled-embedder runs on datasets with mutations.json.
    scale_stages: Option<ScaleStages>,
    reused: bool,
    counts: IndexCounts,
}

/// Incremental-edit and rebuild stages measured after the quality cases.
struct ScaleStages {
    planned_operations: u64,
    applied: controlled::MutationSummary,
    mutation_sync_ms: f64,
    mutation_sync: SyncReport,
    index_bytes_after_mutation: u64,
    rebuild_ms: f64,
    rebuild: SyncReport,
    index_bytes_after_rebuild: u64,
}

fn main() -> Result<()> {
    match parse_args(env::args_os().skip(1))? {
        Parsed::Help => print_help(),
        Parsed::Run(args) => {
            let (report, runs) = run(&args)?;
            let mut stdout = io::stdout().lock();
            if let Some(out) = &args.out {
                let mut file_json = serde_json::to_vec_pretty(&report)?;
                file_json.push(b'\n');
                fs::write(out, file_json)
                    .with_context(|| format!("writing report {}", out.display()))?;
                print_run_summary(&mut stdout, &report, &runs, out)?;
            } else {
                serde_json::to_writer_pretty(&mut stdout, &report)?;
                writeln!(stdout)?;
            }
            for line in slice_summary_lines(&runs) {
                eprintln!("{line}");
            }
        }
    }
    Ok(())
}

fn run(args: &Args) -> Result<(Value, Vec<CaseRun>)> {
    let min_cosine = args.min_cosine.map_or_else(min_cosine, Ok)?;
    let asset_bytes = if args.controlled {
        0
    } else {
        args.runtime
            .assets()
            .iter()
            .try_fold(0, |bytes, (name, _)| {
                let size = fs::metadata(args.assets.join(name))?.len();
                Ok::<_, io::Error>(bytes + size)
            })?
    };
    let start = Instant::now();
    let (mut dataset, fixture_load_ms) = match &args.dataset {
        Some(dir) => {
            let dataset =
                load_dataset(dir).with_context(|| format!("loading dataset {}", dir.display()))?;
            (dataset, elapsed_ms(start))
        }
        None => {
            let fixture_dir = tempfile::tempdir()?;
            let dataset = fixtures::load(fixture_dir.path())?;
            (dataset, elapsed_ms(start))
        }
    };
    let selected = select_cases(&dataset, args.set)?;
    let corpus = corpus_stats(&dataset.sources);
    let aliases = ReportAliases::new(&dataset);
    let dataset_name = dataset.manifest.name.clone();
    let source_events = || {
        dataset
            .sources
            .values()
            .map(|entry| SourceEvent::Source(entry.source.clone()))
    };

    let temp_dir;
    let index_dir = match &args.index {
        IndexMode::Temporary => {
            temp_dir = tempfile::tempdir()?;
            temp_dir.path()
        }
        IndexMode::Create(dir) => {
            fs::create_dir(dir).context("--create-index requires a new directory")?;
            dir
        }
        IndexMode::Reuse(dir) => dir,
    };
    let index = index_dir.join("bench.sqlite");
    let mut config = args.runtime.index_config();
    config.chunk_variant = args.chunk_variant;
    if args.controlled {
        config.model = "controlled-sha256".into();
        config.revision = "1".into();
        config.tokenizer = "none (whole source fits)".into();
        config.dimensions = controlled::DIMENSIONS;
    }
    let make_embedder = || -> Box<dyn Embedder> {
        if args.controlled {
            Box::new(controlled::ControlledEmbedder::new())
        } else {
            Box::new(
                PinnedEmbedder::with_runtime(args.assets.clone(), args.workers, args.runtime)
                    .with_chunk_variant(config.chunk_variant),
            )
        }
    };
    let open_engine =
        || Engine::open_with_search(&index, config.clone(), make_embedder(), args.vector_search);
    let reused = matches!(args.index, IndexMode::Reuse(_));
    if reused {
        ensure!(
            Engine::read_config(&index)? == config,
            "benchmark embedding or chunking configuration differs"
        );
    }
    let start = Instant::now();
    let mut engine = open_engine()?;
    let fresh_open_ms = elapsed_ms(start);
    let mut full_sync_ms = 0.0;
    let mut unchanged_sync_ms = 0.0;
    let mut existing_open_ms = fresh_open_ms;
    let mut full_sync = SyncReport::default();
    let mut unchanged_sync = SyncReport::default();
    if !reused {
        let start = Instant::now();
        full_sync = engine.sync(source_events()).context("full dataset sync")?;
        full_sync_ms = elapsed_ms(start);
        ensure!(
            full_sync.issue_count == 0,
            "full dataset sync: {:?}",
            full_sync.issues
        );

        let start = Instant::now();
        let mut cold_engine = open_engine()?;
        existing_open_ms = elapsed_ms(start);
        let start = Instant::now();
        unchanged_sync = cold_engine
            .sync(source_events())
            .context("unchanged dataset sync")?;
        unchanged_sync_ms = elapsed_ms(start);
        ensure!(
            unchanged_sync.issue_count == 0,
            "unchanged dataset sync: {:?}",
            unchanged_sync.issues
        );
    }
    let index_bytes_after_full_sync = fs::metadata(&index)?.len();
    let counts = engine.validate_snapshot(
        dataset
            .sources
            .values()
            .map(|entry| (entry.source.id.as_str(), entry.revision.as_str())),
    )?;

    let mut runs = Vec::with_capacity(selected.len());
    let options = ExperimentOptions {
        min_cosine,
        fusion: args.fusion,
        lexical_admission: args.lexical_admission,
    };
    for case in &selected {
        let start = Instant::now();
        let mut diagnostics = args.diagnostics.then(QueryDiagnostics::default);
        let (results, stages) = passages::query(
            &mut engine,
            &case.query,
            options,
            diagnostics.as_mut(),
            args.sentences,
            &dataset.sources,
        )
        .with_context(|| format!("query {}", case.id))?;
        let elapsed_ms = (elapsed_ms(start) - stages.diagnostics_ms).max(0.0);
        validate_results(&results, &dataset.sources)
            .with_context(|| format!("query {}", case.id))?;
        let score = score_case(&case.locations(), &results);
        runs.push(CaseRun {
            id: case.id.clone(),
            slice: case.slice.clone(),
            set: case.set,
            query: case.query.clone(),
            judgments: case.judgments.clone(),
            elapsed_ms,
            stages: json!({
                "model_initialization_ms": stages.model_initialization_ms,
                "embedding_ms": stages.embedding_ms,
                "semantic_ms": stages.semantic_ms,
                "semantic_precise_ms": stages.semantic_precise_ms,
                "lexical_ms": stages.lexical_ms,
                "ranking_ms": stages.ranking_ms,
            }),
            results,
            score,
            candidates: diagnostics.map(|diagnostics| {
                let ranked = |candidates: &[nqt_local::Candidate]| {
                    candidates.iter().enumerate().map(|(index, candidate)| json!({
                        "rank": index + 1,
                        "similarity": candidate.score,
                        "locations": locations_json(&candidate.locations, args.redact, &aliases),
                    })).collect::<Vec<_>>()
                };
                json!({
                    "semantic_before_gate": ranked(&diagnostics.semantic_neighbors),
                    "semantic_admitted": diagnostics.semantic_admitted,
                    "lexical_before_admission": ranked(&diagnostics.lexical_before_admission),
                    "lexical_admitted": ranked(&diagnostics.lexical_candidates),
                })
            }),
        });
    }

    // Keep the main arm's timings and diagnostics independent of the sweep.
    let mut sweep = Vec::new();
    for &gate in &args.sweep_cosine {
        let mut trials = runs.clone();
        for (case, trial) in selected.iter().zip(&mut trials) {
            let (results, _) = passages::query(
                &mut engine,
                &case.query,
                ExperimentOptions {
                    min_cosine: gate,
                    ..options
                },
                None,
                args.sentences,
                &dataset.sources,
            )
            .with_context(|| format!("query {} at gate {gate}", case.id))?;
            validate_results(&results, &dataset.sources)
                .with_context(|| format!("query {} at gate {gate}", case.id))?;
            trial.score = score_case(&case.locations(), &results);
            trial.results = results;
        }
        if args.redact {
            trials = aliased_runs(&trials, &aliases);
        }
        sweep.push(json!({
            "gate": gate,
            "rank1": trials.iter().filter(|trial| trial.score.first_relevant_rank == Some(1)).count(),
            "quality": quality_summary(&trials),
        }));
    }

    // Controlled scale stages: rehearse incremental edits and a rebuild
    // against the dataset's mutation plan, held in memory so the corpus on
    // disk stays pristine for the CLI-level runs.
    let scale_plan = if args.controlled && matches!(args.index, IndexMode::Temporary) {
        match &args.dataset {
            Some(dir) => controlled::load_mutation_plan(dir)?,
            None => None,
        }
    } else {
        None
    };
    let scale_stages = match scale_plan {
        Some(plan) => {
            let planned_operations = plan.operations.len() as u64;
            let start = Instant::now();
            let mut mutated = std::mem::take(&mut dataset.sources);
            let applied =
                controlled::apply_mutations(&mut mutated, &plan).context("mutation plan")?;
            let mutated_events = || {
                mutated
                    .values()
                    .map(|entry| SourceEvent::Source(entry.source.clone()))
            };
            let mutation_sync = engine.sync(mutated_events()).context("mutation re-sync")?;
            let mutation_sync_ms = elapsed_ms(start);
            ensure!(
                mutation_sync.issues.is_empty(),
                "mutation re-sync: {:?}",
                mutation_sync.issues
            );
            let index_bytes_after_mutation = fs::metadata(&index)?.len();

            let start = Instant::now();
            let rebuild = Engine::rebuild_with_search(
                &index,
                config.clone(),
                make_embedder(),
                mutated_events(),
                args.vector_search,
            )
            .context("explicit rebuild")?;
            let rebuild_ms = elapsed_ms(start);
            ensure!(
                rebuild.issues.is_empty(),
                "explicit rebuild: {:?}",
                rebuild.issues
            );
            let index_bytes_after_rebuild = fs::metadata(&index)?.len();
            drop(mutated);
            Some(ScaleStages {
                planned_operations,
                applied,
                mutation_sync_ms,
                mutation_sync,
                index_bytes_after_mutation,
                rebuild_ms,
                rebuild,
                index_bytes_after_rebuild,
            })
        }
        None => None,
    };
    let inference_device = engine.inference_device();
    drop(engine);

    let measurements = Measurements {
        fixture_load_ms,
        fresh_open_ms,
        existing_open_ms,
        full_sync_ms,
        full_sync,
        index_bytes_after_full_sync,
        unchanged_sync_ms,
        unchanged_sync,
        index_bytes: fs::metadata(&index)?.len(),
        scale_stages,
        reused,
        counts,
    };
    let mut report = report_json(
        &dataset_name,
        &corpus,
        &aliases,
        &runs,
        &measurements,
        &config,
        args.workers,
        args.controlled,
        args.runtime,
        args.redact,
    )?;
    report["configuration"] = json!({
        "build_revision": option_env!("NQT_BUILD_REVISION"),
        "build_source_state": option_env!("NQT_BUILD_SOURCE_STATE"),
        "build_profile": env!("NQT_BUILD_PROFILE"),
        "index": config,
        "vector_search": args.vector_search.label(),
        "runtime": if args.controlled { "controlled-sha256" } else { args.runtime.label() },
        "inference_device": inference_device,
        "onnx_runtime_version": args.runtime.label().starts_with("onnx-").then_some("1.31.0"),
        "precision": args.runtime.precision(),
        "model_asset_sha256": (!args.controlled).then(|| args.runtime.assets().iter().copied().collect::<BTreeMap<_, _>>()),
        "model_asset_bytes": asset_bytes,
        "workers": if args.controlled { 1 } else { args.workers },
        "model_token_budget_including_special_tokens": (!args.controlled).then_some(args.runtime.max_tokens()),
        "chunking": if args.controlled { "whole source always fits" } else { "short sources intact; Markdown sections, paragraphs, sentences and token-bounded fallback" },
        "passage_token_budget_including_special_tokens": (!args.controlled).then_some(args.chunk_variant.passage_budget().unwrap_or_else(|| args.runtime.max_tokens())),
        "heading_enrichment": !args.controlled && args.chunk_variant != ChunkVariant::NoHeadings,
        "max_overlap_bytes": if args.chunk_variant == ChunkVariant::Overlap { 128 } else { 0 },
        "returned_excerpt": if args.sentences { "lexical-sentence-v1" } else { "indexed-passage" },
        "semantic_min_cosine": min_cosine,
        "candidate_limit": {"per_case": "max(query.limit, minimum), zero for query.limit = 0", "minimum": MIN_CANDIDATES},
        "lexical": args.lexical_admission.describe(),
        "ranking": args.fusion.describe(),
        "case_set": args.set.label(),
        "diagnostics": args.diagnostics,
    });
    if !sweep.is_empty() {
        report["calibration_sweep"] = json!(sweep);
    }
    Ok((report, runs))
}

/// Corpus dimensions reported alongside the measurements, snapshotted before
/// any in-memory mutation rehearsal.
fn corpus_stats(sources: &BTreeMap<String, DatasetSource>) -> Value {
    json!({
        "sources": sources.len(),
        "source_bytes": sources.values().map(|entry| entry.source.text.len()).sum::<usize>(),
        "source_words_whitespace_split": sources.values().map(|entry| entry.source.text.split_whitespace().count()).sum::<usize>(),
    })
}

/// Cases to run after `--set` filtering, with a clear error when the named set
/// has no cases.
fn select_cases(dataset: &LoadedDataset, filter: SetFilter) -> Result<Vec<&Case>> {
    let selected: Vec<&Case> = dataset
        .cases
        .iter()
        .filter(|case| filter.matches(case.set))
        .collect();
    ensure!(!selected.is_empty(), "{}", selection_error(dataset, filter));
    Ok(selected)
}

fn selection_error(dataset: &LoadedDataset, filter: SetFilter) -> String {
    if filter == SetFilter::All {
        return format!("dataset {:?} has no cases", dataset.manifest.name);
    }
    let available = dataset.cases_by_set();
    if available.len() == 1 && available.contains_key(&None) {
        return format!(
            "dataset {:?} labels no case sets, so only --set all is valid ({} unlabeled cases)",
            dataset.manifest.name,
            dataset.cases.len()
        );
    }
    let listed = available
        .iter()
        .map(|(set, cases)| format!("{}: {}", set_label(*set), cases.len()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "dataset {:?} has no {} cases; available sets: {listed}",
        dataset.manifest.name,
        filter.label()
    )
}

/// Stable opaque aliases: ids sorted ascending map to `{prefix}-01`,
/// `{prefix}-02`, ... so the same names always yield the same aliases and
/// redacted reports stay comparable across runs.
struct Aliases {
    by_id: BTreeMap<String, String>,
    fallback: &'static str,
}

impl Aliases {
    fn new(
        prefix: &str,
        fallback: &'static str,
        ids: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        let unique: BTreeSet<String> = ids.into_iter().map(|id| id.as_ref().to_string()).collect();
        Self {
            by_id: unique
                .into_iter()
                .enumerate()
                .map(|(index, id)| {
                    let alias = format!("{prefix}-{:02}", index + 1);
                    (id, alias)
                })
                .collect(),
            fallback,
        }
    }

    fn alias(&self, id: &str) -> &str {
        self.by_id
            .get(id)
            .map(String::as_str)
            .unwrap_or(self.fallback)
    }
}

/// Every alias map for one report. Source aliases cover the corpus; case and
/// slice aliases cover every dataset case, so aliases hold regardless of
/// `--set` filtering.
struct ReportAliases {
    sources: Aliases,
    cases: Aliases,
    slices: Aliases,
}

impl ReportAliases {
    fn new(dataset: &LoadedDataset) -> Self {
        Self {
            sources: Aliases::new("s", "s-??", dataset.sources.keys().map(String::as_str)),
            cases: Aliases::new(
                "c",
                "c-??",
                dataset.cases.iter().map(|case| case.id.as_str()),
            ),
            slices: Aliases::new(
                "slice",
                "slice-??",
                dataset.cases.iter().map(|case| case.slice.as_str()),
            ),
        }
    }
}

/// The full report. Redacted reports keep every number and set label but
/// replace queries, judgments, source paths, case ids, slice labels and the
/// dataset name with stable placeholders, so private corpora stay shareable.
#[allow(clippy::too_many_arguments)]
fn report_json(
    dataset_name: &str,
    corpus: &Value,
    aliases: &ReportAliases,
    runs: &[CaseRun],
    measurements: &Measurements,
    config: &IndexConfig,
    workers: usize,
    controlled: bool,
    runtime: InferenceRuntime,
    redacted: bool,
) -> Result<Value> {
    // Aliased copies of the runs, so every emitted id, slice and id list is
    // opaque; judgments and results keep their real offsets for scoring.
    let redacted_runs;
    let runs: &[CaseRun] = if redacted {
        redacted_runs = aliased_runs(runs, aliases);
        &redacted_runs
    } else {
        runs
    };
    let dataset_label = if redacted { "private" } else { dataset_name };
    let cases = runs
        .iter()
        .map(|run| case_json(run, redacted, aliases))
        .collect::<Vec<_>>();
    let full_sync = sync_json(&measurements.full_sync, measurements.full_sync_ms, redacted)?;
    let unchanged_sync = sync_json(
        &measurements.unchanged_sync,
        measurements.unchanged_sync_ms,
        redacted,
    )?;
    let mut report = json!({
        "fixture": dataset_label,
        "dataset": dataset_label,
        "reference_index_config": config,
        "backend": if controlled {
            "controlled SHA-256 f32 (synthetic vectors; load testing only)"
        } else { runtime.label() },
        "embedder": if controlled { "controlled-sha256-384" } else { runtime.label() },
        "workers": workers,
        "target": {"arch": env::consts::ARCH, "os": env::consts::OS},
        "debug_assertions": cfg!(debug_assertions),
        "corpus": {
            "sources": corpus["sources"],
            "source_bytes": corpus["source_bytes"],
            "source_words_whitespace_split": corpus["source_words_whitespace_split"],
            "chunks_including_duplicates": measurements.counts.chunks,
            "unique_vectors": measurements.counts.vectors,
            "index_bytes": measurements.index_bytes,
            "index_bytes_after_full_sync": (!measurements.reused).then_some(measurements.index_bytes_after_full_sync),
        },
        "fixture_load_ms": measurements.fixture_load_ms,
        "index_mode": if measurements.reused { "reused" } else { "fresh" },
        "fresh_index_open_ms": (!measurements.reused).then_some(measurements.fresh_open_ms),
        "existing_index_open_ms": measurements.existing_open_ms,
        "full_sync": (!measurements.reused).then_some(full_sync),
        "unchanged_sync": (!measurements.reused).then_some(unchanged_sync),
        "warm_query_ms": latency_summary(runs, |run| run.elapsed_ms),
        "warm_semantic_ms": latency_summary(runs, |run| run.stages["semantic_precise_ms"].as_f64().unwrap_or_default()),
        "scoring": {
            "offset_unit": "UTF-8 bytes",
            "rank_hit_rule": "positive overlap with a judged span in the same source revision",
            "early_cutoff": EARLY_CUTOFF,
            "early_missing_ranks": "count as misses",
            "span_recall": "share of distinct judged source ranges hit",
            "passage_precision": "share of returned bytes overlapping judged spans; undefined without returned bytes",
            "duplicates": "coverage counts each source byte once; precision unions relative offsets across locations; only the first matching rank for identical text earns rank and precision credit",
        },
        "case_counts": case_counts(runs),
        "quality": quality_summary(runs),
        "cases": cases,
    });
    if let Some(scale) = &measurements.scale_stages {
        report["scale_stages"] = json!({
            "note": "controlled embedder only; the mutation plan is applied to loaded sources, not to the dataset directory on disk",
            "planned_operations": scale.planned_operations,
            "applied": {
                "appended": scale.applied.appended,
                "moved": scale.applied.moved,
                "deleted": scale.applied.deleted,
                "added": scale.applied.added,
            },
            "mutation_sync": sync_json(&scale.mutation_sync, scale.mutation_sync_ms, redacted)?,
            "index_bytes_after_mutation": scale.index_bytes_after_mutation,
            "explicit_rebuild": sync_json(&scale.rebuild, scale.rebuild_ms, redacted)?,
            "index_bytes_after_rebuild": scale.index_bytes_after_rebuild,
        });
    }
    if redacted {
        report["redacted"] = json!(true);
        report["redaction"] = json!({
            "aliased_sources": aliases.sources.by_id.len(),
            "aliased_cases": aliases.cases.by_id.len(),
            "aliased_slices": aliases.slices.by_id.len(),
        });
    }
    Ok(report)
}

/// Aliased copies of the runs used to build a redacted report, so every
/// emitted id, slice and id list is opaque; judgments and results keep
/// their real offsets for scoring.
fn aliased_runs(runs: &[CaseRun], aliases: &ReportAliases) -> Vec<CaseRun> {
    runs.iter()
        .map(|run| {
            let mut run = run.clone();
            run.id = aliases.cases.alias(&run.id).to_string();
            run.slice = aliases.slices.alias(&run.slice).to_string();
            run
        })
        .collect()
}

fn case_json(run: &CaseRun, redacted: bool, aliases: &ReportAliases) -> Value {
    let mut value = json!({
        "id": run.id,
        "slice": run.slice,
        "set": set_label(run.set),
        "query": query_json(&run.query, &run.id, redacted),
        "judgments": judgments_json(&run.judgments, redacted, aliases),
        "elapsed_ms": run.elapsed_ms,
        "stages": run.stages,
        "results": results_json(&run.results, redacted, aliases),
        "score": run.score,
        "ndcg": if run.judgments.iter().all(|span| span.grade.is_some()) {
            normalized_discounted_gain(&run.judgments, &run.results)
        } else {
            None
        },
    });
    if let Some(candidates) = &run.candidates {
        value["candidates"] = candidates.clone();
    }
    value
}

fn query_json(query: &Query, id: &str, redacted: bool) -> Value {
    if redacted {
        // Query text, hints and filters may quote private text.
        json!({"id": format!("q-{id}"), "limit": query.limit})
    } else {
        json!(query)
    }
}

/// Reported judgments with their relevance grades. Grades are plain numbers
/// and stay in both modes; the location fields follow the redaction rules.
fn judgments_json(judged: &[JudgedSpan], redacted: bool, aliases: &ReportAliases) -> Value {
    json!(
        judged
            .iter()
            .map(|span| {
                let location = &span.location;
                if redacted {
                    // Revisions hash private text; keep only aliases, offsets and grades.
                    json!({
                        "source_id": aliases.sources.alias(&location.source_id),
                        "start": location.start,
                        "end": location.end,
                        "grade": span.grade,
                    })
                } else {
                    json!({
                        "source_id": location.source_id,
                        "revision": location.revision,
                        "start": location.start,
                        "end": location.end,
                        "grade": span.grade,
                    })
                }
            })
            .collect::<Vec<_>>()
    )
}

fn locations_json(locations: &[Location], redacted: bool, aliases: &ReportAliases) -> Value {
    if redacted {
        // Revisions hash private text; keep only aliases and byte offsets.
        json!(
            locations
                .iter()
                .map(|location| json!({
                    "source_id": aliases.sources.alias(&location.source_id),
                    "start": location.start,
                    "end": location.end,
                }))
                .collect::<Vec<_>>()
        )
    } else {
        json!(locations)
    }
}

fn results_json(results: &[SearchResult], redacted: bool, aliases: &ReportAliases) -> Value {
    json!(
        results
            .iter()
            .map(|result| {
                let locations = locations_json(&result.locations, redacted, aliases);
                if redacted {
                    // Returned passages quote private corpus text.
                    json!({"locations": locations, "score": result.score})
                } else {
                    json!({"text": result.text, "locations": locations, "score": result.score})
                }
            })
            .collect::<Vec<_>>()
    )
}

fn sync_json(report: &SyncReport, elapsed_ms: f64, redacted: bool) -> Result<Value> {
    let mut stages = serde_json::to_value(report)?;
    if redacted {
        // Issue text may name private files or quote their contents.
        stages["issues"] = json!([]);
    }
    Ok(json!({"elapsed_ms": elapsed_ms, "stages_and_counts": stages}))
}

fn case_counts(runs: &[CaseRun]) -> Value {
    let mut by_set = BTreeMap::<&str, usize>::new();
    let mut by_slice = BTreeMap::<&str, usize>::new();
    for run in runs {
        *by_set.entry(set_label(run.set)).or_default() += 1;
        *by_slice.entry(run.slice.as_str()).or_default() += 1;
    }
    json!({"by_set": by_set, "by_slice": by_slice})
}

/// One summary line per slice, for stderr.
fn slice_summary_lines(runs: &[CaseRun]) -> Vec<String> {
    let mut by_slice = BTreeMap::<&str, Vec<&CaseRun>>::new();
    for run in runs {
        by_slice.entry(run.slice.as_str()).or_default().push(run);
    }
    by_slice
        .into_iter()
        .map(|(slice, slice_runs)| {
            let quality = quality_summary(slice_runs.iter().copied());
            format!(
                "slice {slice}: {} cases, mean answer coverage {}, mean span recall {}, missed answerable {}, false positives {}",
                slice_runs.len(),
                metric(&quality["mean_answer_coverage"]),
                metric(&quality["mean_span_recall"]),
                quality["missed_answerable_count"],
                quality["false_positive_count"],
            )
        })
        .collect()
}

/// Short human summary for stdout when the full report went to a file.
fn print_run_summary(
    stdout: &mut impl Write,
    report: &Value,
    runs: &[CaseRun],
    out: &Path,
) -> Result<()> {
    let quality = quality_summary(runs);
    let sets = report["case_counts"]["by_set"]
        .as_object()
        .map(|sets| {
            sets.iter()
                .map(|(set, count)| format!("{set}: {count}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    writeln!(stdout, "report written to {}", out.display())?;
    writeln!(
        stdout,
        "dataset {:?}: {} cases ({}); mean answer coverage {}, mean span recall {}, missed answerable {}, false positives {}",
        report["dataset"].as_str().unwrap_or("?"),
        runs.len(),
        sets,
        metric(&quality["mean_answer_coverage"]),
        metric(&quality["mean_span_recall"]),
        quality["missed_answerable_count"],
        quality["false_positive_count"],
    )?;
    Ok(())
}

/// Quality metrics may be undefined without answerable cases.
fn metric(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "n/a".to_string(), |value| format!("{value:.3}"))
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn latency_summary(runs: &[CaseRun], time: impl Fn(&CaseRun) -> f64) -> Value {
    let mut times: Vec<_> = runs
        .iter()
        .filter(|run| run.stages["model_initialization_ms"].as_u64().unwrap_or(0) == 0)
        .map(time)
        .collect();
    times.sort_unstable_by(f64::total_cmp);
    let percentile = |percentage: usize| {
        let rank = (times.len() * percentage).div_ceil(100);
        rank.checked_sub(1).map(|index| times[index])
    };
    json!({
        "samples": times.len(),
        "sampling": "retained engine; excludes queries that initialized the model",
        "min": times.first(),
        "median_nearest_rank": percentile(50),
        "p95_nearest_rank": percentile(95),
        "max": times.last(),
    })
}

fn quality_summary<'a>(runs: impl IntoIterator<Item = &'a CaseRun>) -> Value {
    let runs: Vec<&CaseRun> = runs.into_iter().collect();
    let answerable: Vec<_> = runs
        .iter()
        .filter(|run| !run.judgments.is_empty())
        .collect();
    let answerable_mean = |metric: fn(&CaseScore) -> f64| {
        let total: f64 = answerable.iter().map(|run| metric(&run.score)).sum();
        (!answerable.is_empty()).then(|| total / answerable.len() as f64)
    };
    let mut cases_by_slice = BTreeMap::new();
    for run in &runs {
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
    // Only fully graded answerable cases contribute, so ungraded sets (the
    // M1 fixture) report null instead of a number over defaulted grades.
    let graded: Vec<_> = answerable
        .iter()
        .filter(|run| run.judgments.iter().all(|span| span.grade.is_some()))
        .collect();
    let mean_ndcg = (!graded.is_empty()).then(|| {
        graded
            .iter()
            .map(|run| normalized_discounted_gain(&run.judgments, &run.results).unwrap_or_default())
            .sum::<f64>()
            / graded.len() as f64
    });
    json!({
        "answerable_cases": answerable.len(),
        "unanswerable_cases": unanswerable_cases,
        "cases_by_slice": cases_by_slice,
        "mean_answer_coverage": answerable_mean(|score| score.answer_coverage.unwrap_or_default()),
        "byte_weighted_passage_precision_answerable": (returned_bytes > 0).then(|| relevant_bytes as f64 / returned_bytes as f64),
        "mean_span_recall": answerable_mean(|score| score.span_recall.unwrap_or_default()),
        "mean_precision_at_3": answerable_mean(|score| score.precision_at_3),
        "mean_reciprocal_rank": answerable_mean(|score| score.reciprocal_rank),
        "mean_ndcg": mean_ndcg,
        "missed_answerable_count": missed.len(),
        "missed_answerable_cases": missed,
        "false_abstention_count": false_abstentions.len(),
        "false_abstention_cases": false_abstentions,
        "false_positive_count": false_positives.len(),
        "false_positive_cases": false_positives,
        "correct_abstention_count": unanswerable_cases - false_positives.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nqt_core::dataset::DatasetManifest;
    use nqt_local::model::reference_config;

    fn parse(values: &[&str]) -> Result<Parsed> {
        parse_args(values.iter().map(OsString::from))
    }

    fn run_parsed(values: &[&str]) -> Args {
        match parse(values).unwrap() {
            Parsed::Run(args) => args,
            Parsed::Help => panic!("expected a run"),
        }
    }

    #[test]
    fn m1_invocation_keeps_its_defaults() {
        let args = run_parsed(&["assets"]);
        assert_eq!(args.workers, 2);
        assert_eq!(args.set, SetFilter::All);
        assert!(!args.redact);
        assert!(!args.controlled);
        assert_eq!(args.dataset, None);
        assert_eq!(args.out, None);
    }

    #[test]
    fn controlled_embedder_flag_needs_no_value() {
        let args = run_parsed(&[
            "ignored-model-dir",
            "2",
            "--controlled-embedder",
            "--out",
            "r.json",
        ]);
        assert!(args.controlled);
        assert_eq!(args.workers, 2);
        assert_eq!(args.out, Some(PathBuf::from("r.json")));
    }

    #[test]
    fn ws5_arms_default_to_the_reference_and_validate_combinations() {
        let args = run_parsed(&["assets"]);
        assert_eq!(args.fusion, Fusion::RrfEqual);
        assert_eq!(args.lexical_admission, LexicalAdmission::Evidence);

        let args = run_parsed(&[
            "assets",
            "--fusion",
            "semantic-first",
            "--lexical-admission",
            "idf",
            "--lexical-idf-min",
            "10",
        ]);
        assert_eq!(args.fusion, Fusion::SemanticFirst);
        assert_eq!(args.lexical_admission, LexicalAdmission::Idf(10.0));

        let error = parse(&["assets", "--fusion", "rrf"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown --fusion"), "{error}");
        let error = parse(&["assets", "--lexical-admission", "bm25"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown --lexical-admission"), "{error}");
        let error = parse(&["assets", "--lexical-admission", "idf"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("requires --lexical-idf-min"), "{error}");
        let error = parse(&["assets", "--lexical-idf-min", "7"])
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("requires --lexical-admission idf"),
            "{error}"
        );
        let error = parse(&[
            "assets",
            "--lexical-admission",
            "evidence",
            "--lexical-idf-min",
            "7",
        ])
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("requires --lexical-admission idf"),
            "{error}"
        );
        let error = parse(&[
            "assets",
            "--lexical-admission",
            "idf",
            "--lexical-idf-min",
            "-1",
        ])
        .unwrap_err()
        .to_string();
        assert!(error.contains("non-negative"), "{error}");
    }

    #[test]
    fn reuse_checks_snapshot_and_redacts_intermediate_ranks() {
        let dir = tempfile::tempdir().unwrap();
        let dataset = dir.path().join("dataset");
        fs::create_dir(&dataset).unwrap();
        write_synthetic_dataset(&dataset);
        let index = dir.path().join("index");
        let args = [
            "unused",
            "--controlled-embedder",
            "--redact",
            "--diagnostics",
            "--min-cosine",
            "0.81",
            "--dataset",
            dataset.to_str().unwrap(),
        ];
        let run_mode = |mode| {
            let mut args = args.to_vec();
            args.extend([mode, index.to_str().unwrap()]);
            run(&run_parsed(&args)).map(|(report, _)| report)
        };
        let fresh = run_mode("--create-index").unwrap();
        let reused = run_mode("--reuse-index").unwrap();
        assert_eq!(reused["index_mode"], "reused");
        assert_eq!(reused["full_sync"], Value::Null);
        assert_eq!(reused["fresh_index_open_ms"], Value::Null);
        assert_eq!(fresh["quality"], reused["quality"]);
        let candidates = &reused["cases"][0]["candidates"];
        assert_eq!(fresh["cases"][0]["candidates"], *candidates);
        assert!(candidates["semantic_before_gate"].as_array().unwrap().len() >= 2);
        let dump = candidates.to_string();
        for secret in [
            "notes-a.md",
            "notes-b.md",
            "cafebabe",
            "První",
            "confidential",
        ] {
            assert!(!dump.contains(secret));
        }

        fs::write(
            dataset.join("corpus/added.md"),
            "Source added after indexing.",
        )
        .unwrap();
        assert!(
            run_mode("--reuse-index")
                .unwrap_err()
                .to_string()
                .contains("snapshot differs")
        );
    }

    #[test]
    fn flags_parse_in_any_position() {
        let args = run_parsed(&[
            "--redact",
            "--dataset",
            "d",
            "assets",
            "3",
            "--out",
            "r.json",
            "--set",
            "held-out",
        ]);
        assert_eq!(args.assets, PathBuf::from("assets"));
        assert_eq!(args.workers, 3);
        assert_eq!(args.dataset, Some(PathBuf::from("d")));
        assert_eq!(args.set, SetFilter::HeldOut);
        assert!(args.redact);
        assert_eq!(args.out, Some(PathBuf::from("r.json")));
    }

    #[test]
    fn help_is_recognized_anywhere() {
        assert!(matches!(parse(&["-h"]).unwrap(), Parsed::Help));
        assert!(matches!(
            parse(&["assets", "--help"]).unwrap(),
            Parsed::Help
        ));
    }

    #[test]
    fn invalid_invocations_fail_with_clear_errors() {
        assert!(
            parse(&[])
                .unwrap_err()
                .to_string()
                .contains("Usage: nqt-bench")
        );
        assert!(
            parse(&["a", "2", "c"])
                .unwrap_err()
                .to_string()
                .contains("Usage: nqt-bench")
        );
        assert!(
            parse(&["a", "--wat"])
                .unwrap_err()
                .to_string()
                .contains("unknown argument --wat")
        );
        let error = parse(&["a", "0"]).unwrap_err().to_string();
        assert!(
            error.contains("workers must be a positive integer"),
            "{error}"
        );
        let error = parse(&["a", "--set", "validation"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown --set"), "{error}");
        let error = parse(&["a", "--dataset"]).unwrap_err().to_string();
        assert!(error.contains("--dataset needs a value"), "{error}");
        let error = parse(&["a", "--out"]).unwrap_err().to_string();
        assert!(error.contains("--out needs a value"), "{error}");
    }

    #[test]
    fn source_aliases_are_stable_sorted_and_opaque() {
        let aliases = Aliases::new("s", "s-??", ["b.md", "a.md", "c.md", "a.md"]);
        assert_eq!(aliases.alias("a.md"), "s-01");
        assert_eq!(aliases.alias("a.md"), "s-01");
        assert_eq!(aliases.alias("b.md"), "s-02");
        assert_eq!(aliases.alias("c.md"), "s-03");
        assert_eq!(aliases.alias("missing.md"), "s-??");
        let again = Aliases::new("s", "s-??", ["a.md", "b.md", "c.md"]);
        assert_eq!(aliases.by_id, again.by_id);
    }

    #[test]
    fn case_and_slice_aliases_are_stable_sorted_and_opaque() {
        let dataset = test_dataset(vec![
            labeled_case("q3-reorg-salary", "reorg-salaries", None),
            labeled_case("ceo-pay-ratio", "compensation", None),
            labeled_case("q3-reorg-salary", "reorg-salaries", None),
        ]);
        let aliases = ReportAliases::new(&dataset);
        assert_eq!(aliases.cases.alias("ceo-pay-ratio"), "c-01");
        assert_eq!(aliases.cases.alias("q3-reorg-salary"), "c-02");
        assert_eq!(aliases.slices.alias("compensation"), "slice-01");
        assert_eq!(aliases.slices.alias("reorg-salaries"), "slice-02");
        assert_eq!(aliases.cases.alias("unseen"), "c-??");
        // The aliases hold regardless of --set filtering: they cover every
        // dataset case up front.
        let filtered = test_dataset(vec![labeled_case("ceo-pay-ratio", "compensation", None)]);
        assert_eq!(
            ReportAliases::new(&filtered).cases.alias("ceo-pay-ratio"),
            "c-01"
        );
    }

    #[test]
    fn set_filtering_selects_cases_by_label() {
        let dataset = test_dataset(vec![
            labeled_case("cal", "en", Some(CaseSet::Calibration)),
            labeled_case("held", "cs", Some(CaseSet::HeldOut)),
            labeled_case("implicit", "cs", None),
        ]);
        let ids = |filter: SetFilter| {
            select_cases(&dataset, filter)
                .unwrap()
                .into_iter()
                .map(|case| case.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(SetFilter::All), ["cal", "held", "implicit"]);
        assert_eq!(ids(SetFilter::Calibration), ["cal"]);
        assert_eq!(ids(SetFilter::HeldOut), ["held"]);
    }

    #[test]
    fn selecting_a_missing_set_errors_with_a_hint() {
        let unlabeled = test_dataset(vec![labeled_case("implicit", "en", None)]);
        let error = select_cases(&unlabeled, SetFilter::Calibration)
            .unwrap_err()
            .to_string();
        assert!(error.contains("labels no case sets"), "{error}");
        assert!(error.contains("only --set all is valid"), "{error}");
        assert!(error.contains("synthetic"), "{error}");

        let mixed = test_dataset(vec![
            labeled_case("cal", "en", Some(CaseSet::Calibration)),
            labeled_case("implicit", "en", None),
        ]);
        let error = select_cases(&mixed, SetFilter::HeldOut)
            .unwrap_err()
            .to_string();
        assert!(error.contains("has no held-out cases"), "{error}");
        assert!(error.contains("calibration: 1"), "{error}");
        assert!(error.contains("unlabeled: 1"), "{error}");

        let empty = test_dataset(vec![]);
        let error = select_cases(&empty, SetFilter::All)
            .unwrap_err()
            .to_string();
        assert!(error.contains("has no cases"), "{error}");
    }

    #[test]
    fn case_counts_group_sets_and_slices() {
        let runs = [
            synthetic_run("a", "en", Some(CaseSet::Calibration)),
            synthetic_run("b", "en", Some(CaseSet::HeldOut)),
            synthetic_run("c", "cs", None),
        ];
        let counts = case_counts(&runs);
        assert_eq!(counts["by_set"]["calibration"], json!(1));
        assert_eq!(counts["by_set"]["held-out"], json!(1));
        assert_eq!(counts["by_set"]["unlabeled"], json!(1));
        assert_eq!(counts["by_slice"]["en"], json!(2));
        assert_eq!(counts["by_slice"]["cs"], json!(1));
    }

    #[test]
    fn redacted_case_runs_leak_no_private_text() {
        let aliases = ReportAliases {
            sources: Aliases::new("s", "s-??", ["private-notes.md"]),
            cases: Aliases::new("c", "c-??", ["q3-reorg-salary"]),
            slices: Aliases::new("slice", "slice-??", ["reorg-salaries"]),
        };
        let raw = synthetic_run("q3-reorg-salary", "reorg-salaries", Some(CaseSet::HeldOut));
        let aliased = aliased_runs(std::slice::from_ref(&raw), &aliases).remove(0);

        let redacted = case_json(&aliased, true, &aliases).to_string();
        for secret in [
            "secret query",
            "Acme",
            "vault room",
            "requirement-private",
            "exclude-private",
            "private-notes.md",
            "cafebaberevision",
            "confidential passage",
            "reorg-salary",
            "reorg-salaries",
        ] {
            assert!(!redacted.contains(secret), "leaked {secret}: {redacted}");
        }
        assert!(redacted.contains("q-c-01"), "{redacted}");
        assert!(redacted.contains("slice-01"), "{redacted}");
        assert!(redacted.contains("s-01"), "{redacted}");
        assert!(redacted.contains("held-out"), "{redacted}");
        assert!(redacted.contains("\"limit\":7"), "{redacted}");
        assert!(redacted.contains("12.5"), "{redacted}");

        let full = case_json(&raw, false, &aliases).to_string();
        assert!(full.contains("secret query about Acme Corp"), "{full}");
        assert!(full.contains("vault room"), "{full}");
        assert!(full.contains("private-notes.md"), "{full}");
        assert!(full.contains("cafebaberevision"), "{full}");
        assert!(full.contains("confidential passage text"), "{full}");
        assert!(full.contains("q3-reorg-salary"), "{full}");
        assert!(full.contains("reorg-salaries"), "{full}");
    }

    #[test]
    fn redacted_dataset_reports_leak_nothing_from_the_loader() {
        let dir = tempfile::tempdir().unwrap();
        write_synthetic_dataset(dir.path());
        let dataset = load_dataset(dir.path()).unwrap();

        // A private dataset without set labels only supports --set all.
        assert_eq!(select_cases(&dataset, SetFilter::All).unwrap().len(), 2);
        let error = select_cases(&dataset, SetFilter::HeldOut)
            .unwrap_err()
            .to_string();
        assert!(error.contains("only --set all is valid"), "{error}");

        let runs = loaded_runs(&dataset);
        let config = test_config();
        let full_sync = SyncReport {
            issues: vec!["issue names notes-a.md".into()],
            ..SyncReport::default()
        };
        let measurements = Measurements {
            fixture_load_ms: 1.0,
            fresh_open_ms: 1.0,
            existing_open_ms: 1.0,
            full_sync_ms: 1.0,
            full_sync: full_sync.clone(),
            index_bytes_after_full_sync: 9,
            unchanged_sync_ms: 1.0,
            unchanged_sync: SyncReport::default(),
            index_bytes: 10,
            scale_stages: None,
            reused: false,
            counts: IndexCounts {
                chunks: 0,
                vectors: 0,
            },
        };
        let corpus = corpus_stats(&dataset.sources);
        let aliases = ReportAliases::new(&dataset);

        let redacted = report_json(
            &dataset.manifest.name,
            &corpus,
            &aliases,
            &runs,
            &measurements,
            &config,
            2,
            false,
            InferenceRuntime::Candle,
            true,
        )
        .unwrap();
        let dump = redacted.to_string();
        for secret in [
            "dovolenou",
            "tajný",
            "confidential",
            "notes-a.md",
            "notes-b.md",
            "dotaz",
            "cafebabe",
            "issue names",
            "q3-reorg-salary",
            "reorg",
            "salary",
            "ceo-pay",
            "compensation",
            "acme-hr-evals",
        ] {
            assert!(!dump.contains(secret), "leaked {secret}: {dump}");
        }
        assert_eq!(redacted["redacted"], json!(true));
        assert_eq!(redacted["redaction"]["aliased_sources"], json!(2));
        assert_eq!(redacted["redaction"]["aliased_cases"], json!(2));
        assert_eq!(redacted["redaction"]["aliased_slices"], json!(2));
        assert_eq!(redacted["dataset"], json!("private"));
        assert_eq!(redacted["fixture"], json!("private"));
        assert_eq!(redacted["case_counts"]["by_set"]["unlabeled"], json!(2));
        assert_eq!(redacted["case_counts"]["by_slice"]["slice-01"], json!(1));
        assert_eq!(redacted["case_counts"]["by_slice"]["slice-02"], json!(1));
        // No case carries grades, so graded ranking stays undefined.
        assert_eq!(redacted["quality"]["mean_ndcg"], Value::Null);
        assert!(dump.contains("q-c-01") && dump.contains("q-c-02"), "{dump}");
        assert!(
            dump.contains("slice-01") && dump.contains("slice-02"),
            "{dump}"
        );
        assert!(dump.contains("s-01") && dump.contains("s-02"), "{dump}");

        let full = report_json(
            &dataset.manifest.name,
            &corpus,
            &aliases,
            &runs,
            &measurements,
            &config,
            2,
            false,
            InferenceRuntime::Candle,
            false,
        )
        .unwrap();
        let dump = full.to_string();
        assert!(dump.contains("dovolenou"), "{dump}");
        assert!(dump.contains("notes-a.md"), "{dump}");
        assert!(dump.contains("issue names notes-a.md"), "{dump}");
        assert!(dump.contains("q3-reorg-salary"), "{dump}");
        assert!(dump.contains("acme-hr-evals"), "{dump}");
        assert!(full.get("redacted").is_none());
    }

    #[test]
    fn require_filters_apply_end_to_end_through_a_loaded_dataset() {
        // Both passages share the query's lexical terms, so both would rank
        // without a hard filter; only the require term separates them.
        let dir = tempfile::tempdir().unwrap();
        let corpus = dir.path().join("corpus");
        fs::create_dir(&corpus).unwrap();
        fs::write(
            corpus.join("matching.md"),
            "Alpha report details Charlie evidence.\n",
        )
        .unwrap();
        fs::write(
            corpus.join("other.md"),
            "Alpha report details Zanzibar evidence.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("manifest.json"),
            r#"{"name": "filters", "provenance": []}"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("cases.json"),
            r#"[{
                "id": "filtered",
                "slice": "s",
                "query": {"text": "alpha report charlie", "require": ["Charlie"]},
                "relevant": [{"source": "matching.md", "text": "Alpha report details Charlie evidence."}]
            }]"#,
        )
        .unwrap();
        let dataset = load_dataset(dir.path()).unwrap();
        let case = &dataset.cases[0];
        assert_eq!(
            case.query.require,
            ["Charlie"],
            "the require key must parse"
        );

        let index = tempfile::tempdir().unwrap();
        let mut engine = Engine::open(
            &index.path().join("bench.sqlite"),
            reference_config(),
            Box::new(controlled::ControlledEmbedder::new()),
        )
        .unwrap();
        engine
            .sync(
                dataset
                    .sources
                    .values()
                    .map(|entry| SourceEvent::Source(entry.source.clone())),
            )
            .unwrap();
        let results = engine.query(&case.query).unwrap();
        validate_results(&results, &dataset.sources).unwrap();
        assert_eq!(results.len(), 1, "{results:?}");
        assert_eq!(results[0].locations[0].source_id, "matching.md");
        assert!(
            results.iter().all(|result| result
                .locations
                .iter()
                .all(|location| location.source_id != "other.md")),
            "the passage without the require term must be excluded: {results:?}"
        );
    }

    #[test]
    fn mean_ndcg_averages_fully_graded_answerable_cases_only() {
        let hit = |source_id: &str| SearchResult {
            text: "text".into(),
            locations: vec![Location {
                source_id: source_id.into(),
                revision: "r1".into(),
                start: 0,
                end: 4,
            }],
            score: 1.0,
        };
        let run = |id: &str, grade: Option<u8>, results: &[SearchResult]| {
            let judged = vec![JudgedSpan {
                location: Location {
                    source_id: id.into(),
                    revision: "r1".into(),
                    start: 0,
                    end: 4,
                },
                grade,
            }];
            let locations: Vec<Location> = judged.iter().map(|s| s.location.clone()).collect();
            CaseRun {
                id: id.into(),
                slice: "s".into(),
                set: None,
                query: Query::default(),
                judgments: judged,
                elapsed_ms: 1.0,
                stages: json!({}),
                results: results.to_vec(),
                score: score_case(&locations, results),
                candidates: None,
            }
        };
        // A perfect graded hit (1.0), a graded miss (0.0), and an ungraded
        // case that must not dilute the mean.
        let runs = [
            run("graded-hit", Some(3), &[hit("graded-hit")]),
            run("graded-miss", Some(1), &[]),
            run("ungraded", None, &[hit("ungraded")]),
        ];
        let quality = quality_summary(runs.iter());
        assert_eq!(quality["mean_ndcg"], json!(0.5));

        let runs = [run("ungraded", None, &[hit("ungraded")])];
        assert_eq!(quality_summary(runs.iter())["mean_ndcg"], Value::Null);
    }

    #[test]
    fn slice_summary_lines_cover_every_slice() {
        let runs = [
            synthetic_run("a", "en", Some(CaseSet::Calibration)),
            synthetic_run("b", "cs", None),
        ];
        let lines = slice_summary_lines(&runs);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("slice cs:"), "{}", lines[0]);
        assert!(lines[1].starts_with("slice en:"), "{}", lines[1]);
    }

    fn labeled_case(id: &str, slice: &str, set: Option<CaseSet>) -> Case {
        Case {
            id: id.into(),
            slice: slice.into(),
            set,
            query: Query::default(),
            judgments: vec![],
        }
    }

    fn test_dataset(cases: Vec<Case>) -> LoadedDataset {
        LoadedDataset {
            manifest: DatasetManifest {
                name: "synthetic".into(),
                provenance: vec![],
            },
            sources: BTreeMap::new(),
            cases,
        }
    }

    fn synthetic_run(id: &str, slice: &str, set: Option<CaseSet>) -> CaseRun {
        let location = Location {
            source_id: "private-notes.md".into(),
            revision: "cafebaberevision".into(),
            start: 3,
            end: 9,
        };
        CaseRun {
            id: id.into(),
            slice: slice.into(),
            set,
            query: Query {
                text: "secret query about Acme Corp".into(),
                hints: vec!["hint mentions the vault room".into()],
                require: vec!["requirement-private".into()],
                exclude: vec!["exclude-private".into()],
                limit: 7,
            },
            judgments: vec![JudgedSpan {
                location: location.clone(),
                grade: Some(3),
            }],
            elapsed_ms: 12.5,
            stages: json!({"embedding_ms": 3}),
            results: vec![SearchResult {
                text: "confidential passage text".into(),
                locations: vec![location],
                score: 0.75,
            }],
            score: score_case(
                &[Location {
                    source_id: "private-notes.md".into(),
                    revision: "cafebaberevision".into(),
                    start: 3,
                    end: 9,
                }],
                &[],
            ),
            candidates: None,
        }
    }

    fn test_config() -> IndexConfig {
        IndexConfig {
            model: "test-model".into(),
            revision: "test-revision".into(),
            tokenizer: "test-tokenizer".into(),
            preprocessing: 1,
            normalization: 1,
            chunking: 1,
            chunk_variant: Default::default(),
            dimensions: 8,
        }
    }

    /// Runs as the engine loop would produce them, from a loaded dataset.
    fn loaded_runs(dataset: &LoadedDataset) -> Vec<CaseRun> {
        dataset
            .cases
            .iter()
            .map(|case| {
                let results = if case.is_unanswerable() {
                    let source = &dataset.sources["notes-b.md"];
                    let end = source.source.text.trim_end().len();
                    vec![SearchResult {
                        text: source.source.text[..end].to_string(),
                        locations: vec![Location {
                            source_id: "notes-b.md".into(),
                            revision: source.revision.clone(),
                            start: 0,
                            end,
                        }],
                        score: 1.0,
                    }]
                } else {
                    let span = &case.judgments[0].location;
                    vec![SearchResult {
                        text: dataset.sources[&span.source_id].source.text[span.start..span.end]
                            .to_string(),
                        locations: vec![span.clone()],
                        score: 1.0,
                    }]
                };
                CaseRun {
                    id: case.id.clone(),
                    slice: case.slice.clone(),
                    set: case.set,
                    query: case.query.clone(),
                    judgments: case.judgments.clone(),
                    elapsed_ms: 1.0,
                    stages: json!({"embedding_ms": 1}),
                    score: score_case(&case.locations(), &results),
                    results,
                    candidates: None,
                }
            })
            .collect()
    }

    fn write_synthetic_dataset(dir: &Path) {
        let corpus = dir.join("corpus");
        fs::create_dir(&corpus).unwrap();
        fs::write(
            corpus.join("notes-a.md"),
            "První tajný odstavec o dovolené.\n",
        )
        .unwrap();
        fs::write(
            corpus.join("notes-b.md"),
            "Second confidential paragraph.\n",
        )
        .unwrap();
        fs::write(
            dir.join("manifest.json"),
            r#"{"name": "acme-hr-evals", "provenance": []}"#,
        )
        .unwrap();
        fs::write(
            dir.join("cases.json"),
            r#"[
                {"id": "q3-reorg-salary", "slice": "reorg-salaries",
                 "query": {"text": "dotaz na dovolenou"},
                 "relevant": [{"source": "notes-a.md", "text": "První tajný odstavec o dovolené."}]},
                {"id": "ceo-pay-ratio", "slice": "compensation",
                 "query": {"text": "confidential question"},
                 "relevant": []}
            ]"#,
        )
        .unwrap();
    }
}
