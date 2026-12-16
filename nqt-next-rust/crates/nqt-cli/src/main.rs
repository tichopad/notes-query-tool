mod discovery;
mod model;
mod paths;
mod progress;

use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use nqt_core::{IndexConfig, Query, SearchResult, SyncReport};
use nqt_local::{Engine, EngineError, VectorSearch, model::InferenceRuntime};
use serde::Serialize;

use crate::discovery::discover;
use crate::model::{Assets, LazyEmbedder};
use crate::paths::{find_knowledge_base, project_dirs};

#[derive(Parser)]
#[command(
    name = "nqt",
    version,
    about = "Search passages in local Markdown and text"
)]
struct Cli {
    /// Knowledge base root; otherwise use the nearest indexed ancestor.
    #[arg(long, global = true)]
    root: Option<PathBuf>,

    /// Override the directory that stores per-root SQLite indexes.
    #[arg(long, global = true)]
    index_dir: Option<PathBuf>,

    /// Use verified model assets from this local directory.
    #[arg(long, global = true)]
    model_dir: Option<PathBuf>,

    /// Use only local or previously cached model assets.
    #[arg(long, global = true)]
    offline: bool,

    /// Maximum CPU workers for model inference.
    #[arg(long, global = true, default_value = "2")]
    workers: NonZeroUsize,

    /// Inference: candle, candle-streaming, onnx-cpu, or onnx-auto (GPU with CPU fallback).
    #[arg(long, global = true, default_value = InferenceRuntime::default().label(), value_parser = parse_runtime)]
    runtime: InferenceRuntime,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Synchronize a knowledge base, defaulting to the current directory if none is indexed.
    Index {
        /// Replace the index only after a complete, successful rebuild.
        #[arg(long)]
        rebuild: bool,
        /// Disable the live progress display on stderr and skip the file count.
        #[arg(long)]
        no_progress: bool,
    },
    /// Search an existing index without scanning the source directory.
    Query {
        /// Natural-language query.
        text: String,
        /// Output search results as JSON.
        #[arg(long)]
        json: bool,
        /// Write query stage timings to stderr as JSON.
        #[arg(long)]
        timings: bool,
        /// Optional keyword hint; can be repeated.
        #[arg(long)]
        hint: Vec<String>,
        /// Literal text required in each result; can be repeated.
        #[arg(long)]
        require: Vec<String>,
        /// Literal text excluded from each result; can be repeated.
        #[arg(long)]
        exclude: Vec<String>,
        /// Maximum results to return.
        #[arg(long, default_value_t = Query::default().limit)]
        limit: usize,
    },
}

#[derive(Serialize)]
struct IndexOutput<'a> {
    #[serde(flatten)]
    report: &'a SyncReport,
    discovery_ms: u64,
    command_ms: u64,
}

fn main() -> ExitCode {
    let started = Instant::now();
    match run(Cli::parse(), started) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("nqt: synchronization was incomplete; see issues in the JSON report");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("nqt: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli, started: Instant) -> Result<bool> {
    let index_dir = match cli.index_dir {
        Some(dir) => dir,
        None => project_dirs()?.data_local_dir().join("indexes"),
    };
    let knowledge_base = find_knowledge_base(cli.root, &index_dir)?;
    let has_index = knowledge_base.initialized;
    let root = knowledge_base.root;
    let path = knowledge_base.index;
    let assets = match cli.model_dir {
        Some(path) => Assets::Local(path),
        None => Assets::Cache {
            offline: cli.offline,
        },
    };
    let embedder = Box::new(LazyEmbedder::new(assets, cli.workers.get(), cli.runtime));

    let mut output = io::stdout().lock();
    match cli.command {
        Command::Index {
            rebuild,
            no_progress,
        } => {
            let config = cli.runtime.index_config();
            std::fs::create_dir_all(&index_dir).with_context(|| {
                format!("could not create index directory {}", index_dir.display())
            })?;
            let before = Instant::now();
            let bar = progress::start(&root, no_progress);
            let mut discovery = before.elapsed();
            let progress = |report: &SyncReport| {
                if let Some(bar) = &bar {
                    progress::update(bar, report);
                }
            };
            let mut events = discover(&root);
            let sources = std::iter::from_fn(|| {
                let before = Instant::now();
                let event = events.next();
                discovery += before.elapsed();
                event
            });
            let report = if rebuild {
                Engine::rebuild_with_progress(
                    &path,
                    config,
                    embedder,
                    sources,
                    VectorSearch::Rust,
                    progress,
                )?
            } else {
                let synced = Engine::open(&path, config, embedder)
                    .and_then(|mut engine| engine.sync_with_progress(sources, progress));
                match synced {
                    Err(error @ EngineError::ConfigMismatch { .. }) => {
                        return Err(error).with_context(|| {
                            format!(
                                "index at {} is incompatible with this version; run nqt index --rebuild",
                                path.display()
                            )
                        });
                    }
                    result => result?,
                }
            };
            if let Some(bar) = bar {
                bar.finish_and_clear();
            }
            write_json(
                &mut output,
                &IndexOutput {
                    report: &report,
                    discovery_ms: milliseconds(discovery),
                    command_ms: milliseconds(started.elapsed()),
                },
            )?;
            Ok(report.issues.is_empty())
        }
        Command::Query {
            text,
            json,
            timings,
            hint,
            require,
            exclude,
            limit,
        } => {
            if !has_index {
                bail!("no index found for {}; run nqt index first", root.display());
            }
            let config = Engine::read_config(&path)?;
            check_query_config(&config, cli.runtime)?;
            let mut engine = Engine::open(&path, config, embedder)?;
            let (results, durations) = engine.query_timed(&Query {
                text,
                hints: hint,
                require,
                exclude,
                limit,
            })?;
            if json {
                write_json(&mut output, &results)?;
            } else {
                write_results(&mut output, &root, &results)?;
                output.flush()?;
            }
            if timings {
                write_json(
                    &mut io::stderr().lock(),
                    &serde_json::json!({
                        "command_ms": milliseconds(started.elapsed()),
                        "inference_device": engine.inference_device(),
                        "model_initialization_ms": durations.model_initialization_ms,
                        "embedding_ms": durations.embedding_ms,
                        "semantic_ms": durations.semantic_ms,
                        "lexical_ms": durations.lexical_ms,
                        "ranking_ms": durations.ranking_ms,
                    }),
                )?;
            }
            Ok(true)
        }
    }
}

fn milliseconds(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

fn write_json(output: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}

fn write_results(output: &mut impl Write, root: &Path, results: &[SearchResult]) -> io::Result<()> {
    if results.is_empty() {
        return writeln!(output, "No relevant passages found.");
    }
    for (index, result) in results.iter().enumerate() {
        if index > 0 {
            writeln!(output)?;
        }
        writeln!(output, "{}. {}", index + 1, result.text)?;
        for location in &result.locations {
            writeln!(
                output,
                "   {} (bytes {}–{})",
                root.join(&location.source_id).display(),
                location.start,
                location.end
            )?;
        }
    }
    Ok(())
}

fn parse_runtime(value: &str) -> Result<InferenceRuntime, String> {
    value.parse()
}

fn check_query_config(config: &IndexConfig, runtime: InferenceRuntime) -> Result<()> {
    let mut available = runtime.index_config();
    // Historical chunking is already reflected in the stored passages.
    available.chunking = config.chunking;
    if available != *config {
        bail!(
            "no compatible query model or configuration for index model {} at revision {}; select its --runtime, use a compatible nqt version, or run nqt index --rebuild",
            config.model,
            config.revision
        );
    }
    Ok(())
}
