# M1 handoff: working retrieval engine

## Reproduce the baseline

Run these commands from `nqt-next-rust/`. Install a stable Rust toolchain and a
C compiler for bundled SQLite. `nqt-core` can be built on its own for WebAssembly.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
rustup target add wasm32-unknown-unknown
cargo build --locked -p nqt-core --target wasm32-unknown-unknown
cargo build --locked --workspace --release
```

`nqt` downloads and verifies the pinned model on first use. To prepare assets
for an offline machine or for the benchmark, put the three files in one
directory. Both binaries verify them against pinned SHA-256 digests.

```sh
export NQT_MODEL_DIR="$(mktemp -d)"
revision=614241f622f53c4eeff9890bdc4f31cfecc418b3
for file in config.json tokenizer.json model.safetensors; do
  curl --fail --location \
    "https://huggingface.co/intfloat/multilingual-e5-small/resolve/$revision/$file" \
    --output "$NQT_MODEL_DIR/$file" || break
done

cargo test --locked --release --workspace -- --ignored
target/release/nqt-bench "$NQT_MODEL_DIR" 2 > m1-report.json
```

The report includes queries, source-span judgments, returned passages and
locations, per-case quality scores and timing samples. First-download time is
outside the indexing and query timings.

```sh
root="$PWD/crates/nqt-bench/fixtures/corpus"
indexes="$(mktemp -d)"
nqt="$PWD/target/release/nqt"
for sync in first unchanged; do
  /usr/bin/time -f "$sync: %e s wall, %U s user, %S s system, %M KiB RSS" \
    "$nqt" index --root "$root" --index-dir "$indexes" \
      --model-dir "$NQT_MODEL_DIR" --offline
done
for run in 1 2 3; do
  /usr/bin/time -f "cold CLI $run: %e s wall, %U s user, %S s system, %M KiB RSS" \
    "$nqt" query --root "$root" --index-dir "$indexes" \
      --model-dir "$NQT_MODEL_DIR" --offline --json --timings \
      'Why did we change hosting?'
done
```

“Cold CLI” means a fresh process with local assets and ordinary OS file
caching. The benchmark separately times queries in one retained engine.

## Measured on the reference laptop (i7-8665U, Linux x86-64, 2 workers)

Fixture corpus: 13 sources, 5,291 bytes, 18 chunk occurrences, 17 unique
vectors, 152 KiB index.

| Operation | Wall | Peak RSS | Notes |
|---|---:|---:|---|
| Full index | 14.3 s | 1.19 GiB | model init 6.0 s, embedding 11.6 s |
| Unchanged sync | 3 ms | 9 MiB | 0 model initializations |
| Cold CLI query | 8.1–8.2 s | 1.19 GiB | model init ≈ 6.0 s of it |
| Warm engine query | median 77 ms, p95 107 ms | — | 24 samples, one per case |
| Benchmark run (index + 24 queries) | 16.3 s | 1.19 GiB | |
| Edit one file | 18.5 s | 1.19 GiB | 1 changed, 1 embedded |
| Move one file | 50 ms | 9 MiB | reused embedding, no model init |
| Delete + exclude | 59 ms | — | 2 deleted, no model init |
| Explicit rebuild | 23.1 s | 1.19 GiB | 11 sources, 15 embedded |

Peak RSS exceeds the provisional 1 GB target: model loading peaks at ~1.19 GiB
(470 MB `model.safetensors` is hashed in memory and loaded from the buffer).
Streaming verification/loading is M3 optimization work. Offline runs were
verified with `strace` network injection: zero connect attempts, results
unchanged.

## Judged retrieval

The fixture has 13 sources (5,291 bytes), 18 chunk occurrences and 17 unique
vectors. The runner scored 24 queries, including four deliberately unanswerable
ones. A relevant hit must overlap the annotated span in the same source
revision. Precision measures how much of the returned text overlaps a judgment.

| Metric | Baseline |
|---|---:|
| Answerable cases with a relevant passage at rank 1 | 14/20 |
| Mean answer coverage / mean span recall | 70% / 70% |
| Byte-weighted passage precision, answerable cases | 11.7% |
| Missed answerable cases, including empty results | 6/20 |
| False abstentions | 2/20 |
| Unanswerable cases with results | 2/4 |

The engine returned the Czech hosting passage for the English question and
grouped the duplicate key passage with both locations. Both Czech→English
benchmark cases missed: `broken-receipts` and `return-after-closing`; probing
showed the small model also fails cs→en on isolated 60-byte passages (the gate
is sensitive to exact bytes, e.g. a trailing newline). The other misses were
`outage-communications`, `hint-backups`, `exclude-other-section`, and
`two-sections-one-source`. `nearby-missing` and `other-access` were false
positives. This small, handcrafted set is a regression baseline.

## Reference configuration and limits

- CPU-only Candle, float32 multilingual-e5-small, 384 dimensions, 512 tokens
  including the model prefix and special tokens, two workers.
- Keep short sources intact. For longer sources, use Markdown structure and
  paragraph and sentence boundaries with a token-budgeted fallback. Return the
  selected chunk as the passage, with no artificial overlap.
- Exact cosine search and FTS5 nominate independently. RRF orders admitted
  candidates; the provisional gate uses cosine ≥ 0.81 or lexical evidence.
  Hints affect ordering but cannot supply that evidence on their own.
- Synchronization streams files but holds the current source and its chunks in
  memory. A result with many identical occurrences includes all their locations.
- The desktop verification host is Linux x86-64. The WebAssembly check builds
  only the portable core; macOS and Windows runtime behavior was not measured.

## Review findings addressed

An independent review of the full diff found three M1 defects, all fixed:

1. Model weights were SHA-256-hashed twice per cold CLI run (provision-time and
   load-time). Provision now verifies only freshly downloaded assets; load-time
   verification in `CandleEmbedder` remains the authoritative check. Cold CLI
   query dropped from ~20 s to ~8 s.
2. `PublishBusy` discarded a completed staged rebuild. The stage now persists
   as `<index>.stage` and the next rebuild publishes it without re-embedding;
   incompatible stale stages are discarded.
3. Orphaned embeddings were reclaimed only on issue-free scans. Cleanup now
   runs on every synchronization, while deletions still require a complete scan.

## M2 starting point

Use the checked-in source-span judgments and `nqt-bench` report as regression
references. Next, prepare realistic English and Czech datasets, define separate
calibration and held-out sets, and measure repeated runs at the PRD scales.
Keep the M1 pipeline fixed while establishing those comparisons.
