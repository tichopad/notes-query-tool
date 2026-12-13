mod embeddings;
mod store;

use anyhow::{ensure, Context, Result};
use clap::{Args, Parser, Subcommand};
use embeddings::{EmbeddingOptions, Embeddings};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, time::Instant};
use walkdir::WalkDir;

#[derive(Parser)]
#[command(about = "Throwaway Rust + SQLite retrieval experiment")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Index {
        directory: PathBuf,
        #[command(flatten)]
        options: Options,
    },
    Search {
        query: String,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Args)]
struct Options {
    #[arg(long, default_value = "nqt-PROTOTYPE.sqlite")]
    db: PathBuf,
    #[command(flatten)]
    embeddings: EmbeddingOptions,
}

fn main() -> Result<()> {
    let start = Instant::now();
    let cli = Cli::parse();
    match cli.command {
        Command::Index { directory, options } => {
            ensure!(directory.is_dir(), "index source must be a directory");
            let mut store = store::open(&options.db)?;
            let mut embeddings = Embeddings::new(options.embeddings)?;
            let model = embeddings.identity();
            let mut indexed = 0;
            let mut skipped = 0;
            let mut chunks_indexed = 0;
            let mut embed_ms = 0.0;
            for entry in WalkDir::new(&directory).sort_by_file_name() {
                let entry = entry?;
                if !entry.file_type().is_file()
                    || !matches!(
                        entry.path().extension().and_then(|s| s.to_str()),
                        Some("md" | "txt")
                    )
                {
                    continue;
                }
                let path = entry.path();
                let source = fs::canonicalize(path)?.to_string_lossy().into_owned();
                let text = fs::read_to_string(path)
                    .with_context(|| format!("reading {}", path.display()))?;
                // Include chunking version in invalidation.
                let hash = format!("{:x}", Sha256::digest(format!("chunks-v1\n{text}")));
                if store.unchanged(&source, &hash, &model)? {
                    skipped += 1;
                    continue;
                }
                let title = path.file_stem().unwrap_or_default().to_string_lossy();
                let chunks = chunk_text(&text, &title);
                let embed_start = Instant::now();
                let vectors = embeddings.embed(&chunks, false)?;
                embed_ms += embed_start.elapsed().as_secs_f64() * 1000.0;
                store.index(&source, &chunks, &model, &vectors)?;
                store.set_hash(&source, &hash)?;
                indexed += 1;
                chunks_indexed += chunks.len();
            }
            println!(
                "{}",
                json!({
                    "indexed_files": indexed, "skipped_files": skipped,
                    "indexed_chunks": chunks_indexed, "embedding_ms": embed_ms,
                    "total_ms": start.elapsed().as_secs_f64() * 1000.0,
                    "embedding_identity": model,
                })
            );
        }
        Command::Search {
            query,
            limit,
            options,
        } => {
            let store = store::open(&options.db)?;
            let mut embeddings = Embeddings::new(options.embeddings)?;
            let model = embeddings.identity();
            let embed_start = Instant::now();
            let vectors = embeddings.embed(std::slice::from_ref(&query), true)?;
            let embedding_ms = embed_start.elapsed().as_secs_f64() * 1000.0;
            let search_start = Instant::now();
            let results = store.search(
                &query,
                vectors.first().map(Vec::as_slice),
                &model,
                limit as usize,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "results": results, "embedding_ms": embedding_ms,
                    "search_ms": search_start.elapsed().as_secs_f64() * 1000.0,
                    "total_ms": start.elapsed().as_secs_f64() * 1000.0,
                    "embedding_identity": model,
                }))?
            );
        }
    }
    Ok(())
}

fn chunk_text(text: &str, title: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    chars
        .chunks(1600)
        .map(|part| format!("{title}\n\n{}", part.iter().collect::<String>()))
        .collect()
}
