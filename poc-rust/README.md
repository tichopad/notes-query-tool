# Rust retrieval PoC

A stripped-down native CLI for exploring Markdown indexing and retrieval, not a replacement for the Node application. It does not demonstrate WASM or mobile support, production deployment, or feature parity with the existing CLI.

## Build and run

Requires a Rust toolchain and native build dependencies. From the repository root:

```sh
cargo build --release --manifest-path poc-rust/Cargo.toml

poc-rust/target/release/nqt-poc index benchdata \
  --db /tmp/opencode/nqt-poc-local.db --provider local
poc-rust/target/release/nqt-poc search "deploying digital signage screens in Eldorado" \
  --db /tmp/opencode/nqt-poc-local.db --provider local --limit 10
```

On this machine the temporary toolchain is installed under `/tmp/opencode`; if `cargo` is not on your PATH:

```sh
export RUSTUP_HOME=/tmp/opencode/nqt-rustup
export CARGO_HOME=/tmp/opencode/nqt-cargo
export PATH="$CARGO_HOME/bin:$PATH"
```

CLI shape:

```text
nqt-poc index <directory> --db <path> [--provider lexical|local|remote] [--model <id>] [--endpoint <url>]
nqt-poc search <query> --db <path> [--provider lexical|local|remote] [--model <id>] [--endpoint <url>] [--limit 10]
```

Use the same provider and model for indexing and searching. Use separate database paths when comparing configurations.

## Providers

- **local:** native `fastembed`; default model `BAAI/bge-small-en-v1.5`. This is an **English-only** model, so Czech and cross-language fixtures are not a fair test of parity with a multilingual baseline. Initial use may download model artifacts.
- For multilingual experiments, pass `--model intfloat/multilingual-e5-small` to both commands. Use `--cache-dir /tmp/opencode/nqt-models` to keep downloaded weights outside the repository.
- **remote:** an OpenAI-compatible embeddings service. Pass the full `/embeddings` URL and model ID; authentication uses `NQT_EMBEDDING_API_KEY`. Note content and queries are sent to that service.
- **lexical:** text-only retrieval; no embedding model or service required.

`cargo build --release --no-default-features --manifest-path poc-rust/Cargo.toml` builds just lexical/remote support without downloading or linking ONNX Runtime. The default build bundles SQLite and links native ONNX Runtime; model weights remain separate.

```sh
poc-rust/target/release/nqt-poc index benchdata \
  --db /tmp/opencode/nqt-poc-lexical.db --provider lexical
poc-rust/target/release/nqt-poc search "CowQM campaign queue background jobs" \
  --db /tmp/opencode/nqt-poc-lexical.db --provider lexical --limit 10

# Set NQT_EMBEDDING_API_KEY in your environment first.
poc-rust/target/release/nqt-poc index benchdata \
  --db /tmp/opencode/nqt-poc-remote.db --provider remote \
  --model text-embedding-3-small --endpoint https://api.openai.com/v1/embeddings
poc-rust/target/release/nqt-poc search "Who is my girlfriend?" \
  --db /tmp/opencode/nqt-poc-remote.db --provider remote \
  --model text-embedding-3-small --endpoint https://api.openai.com/v1/embeddings --limit 10
```

## Timing and quality

```sh
node poc-rust/bench.ts --provider lexical
node poc-rust/bench.ts --provider local --model intfloat/multilingual-e5-small
```

The runner creates a separate scratch database and reports the existing fixtures without enforcing their pass thresholds. **This is a smoke test, not a validated quality benchmark.** Filename relevance does not establish that the returned passage answers a question; synthetic fixtures, missing negative queries, incomplete relevance labels, and repeated tuning on the same examples can all mislead.

Each local-provider command loads the model again. A warm artifact cache avoids downloads, **not model initialization**; repeated CLI invocations are not warm, in-process queries. Report cold download/startup, cached startup, and steady-state inference separately. Remote timings also include network and service latency.

For comparisons, record release build/toolchain, hardware, corpus size, provider/model, cache state, indexing wall time and throughput, model-load time, query latency (including p50/p95), peak memory, and database size. Do not infer a Rust speedup from different models or reduced functionality.

Use `benchdata/` and the queries/expected paths in [`../bench/fixtures.ts`](../bench/fixtures.ts). For fair runtime claims, match model weights, tokenization, query/document prefixes, normalization, truncation, chunking, and ranking settings. The existing benchmark supplies separate vector and lexical queries; this CLI accepts one query, so document which input you use rather than treating the runs as equivalent.

[`../bench/retrieval.ts`](../bench/retrieval.ts) checks the reciprocal rank of the **first** relevant result among the top 10. Finding one expected file can pass a multi-file fixture; it does not establish recall of all relevant notes. Report aggregate MRR@10 alongside file-level recall@10 (deduplicating chunk hits), especially for the CowQM, panel RMA, and pipeline fixtures. These small synthetic fixtures are a smoke test, not a general retrieval-quality claim.

A useful future quality evaluation needs real, held-out questions, manually judged passages from several retrieval systems, graded relevance, and queries with no answer. Time the engine separately on larger corpora; do not conflate better rankings with lower latency.

The included corpus has only **55 notes**, so it also lacks realistic distractors and cannot establish retrieval performance at scale. More documents alone do not fix insufficient query coverage or relevance judgments. Duplicated/generated notes can stress-test latency and memory, but do not validate semantic quality.

## Verification

```sh
cargo test --release --manifest-path poc-rust/Cargo.toml
node poc-rust/smoke.ts
```

The smoke script uses a localhost mock embeddings API to check remote response ordering, incremental indexing, and rejection of invalid responses without destroying existing data. It does not evaluate a real remote model.

## Deliberate shortcuts

- Fixed 1,600-character UTF-8-safe chunks, filename prepended; no Markdown parsing, metadata fields, overlap, or token-budget checks. Models may truncate long chunks.
- BM25 candidates and cosine candidates fused with RRF, then one best chunk per file. No fuzzy search, wikilink ranking, reranker, or named bases.
- Exact vectors are decoded and scanned from SQLite per query, not cached in a SIMD index. This checks feasibility, not the fastest possible Rust implementation.
- Unchanged files are skipped by content hash and provider/model identity. Changed files are replaced atomically but all their chunks are re-embedded; no chunk cache or deleted-file cleanup.
- One embedding configuration per document; indexing another configuration replaces that document. Lexical search works across configurations; vectors only compare matching configurations and dimensions.
- JSON output includes embedding time (including lazy model initialization), database search time, and total time after CLI entry. External wall time also includes native process startup/shutdown.
- This is a throwaway native experiment. Browser storage, mobile integration, GPU acceleration, a persistent model process, and production packaging are not tested.
