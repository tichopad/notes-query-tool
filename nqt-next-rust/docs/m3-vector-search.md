# M3 WS1 — Exact vector search

## Frozen comparison

Hypothesis: SQLite's contiguous vector storage and native exact scan can reduce
warm query latency enough to justify an extra stored copy of vectors and a native
dependency. Compare the exact Rust scan with `sqlite-vec` 0.1.7 `vec0` cosine
KNN on the same normalized 384-dimensional f32 vectors. Keep model assets,
worker budget (two for Candle, one for controlled), pipeline, index inputs,
query filters and limits fixed. `vec0` runs on unfiltered queries; a scalar
sqlite-vec cosine scan handles hard filters and searches beyond the native KNN
limit. Both paths apply eligibility before limiting distinct passages.

Use the default 0.81 cosine gate, FTS5 lexical evidence and equal-weight RRF.
Both retrievers use `max(query.limit, 50)` candidates for nonzero limits.
Compare semantic candidates in rank order before the gate, then semantic
admission, lexical ranks and final ordered results with their locations.
Scoring stays at UTF-8 bytes, positive overlap within the same source revision,
cutoff 3 (missing ranks count as misses), one rank credit per duplicate passage
and unioned coverage. Report grades only where fully judged.

- Establish exact Rust agreement with M2 first. For the experiment, screen the
  single fixed sqlite-vec variant on public-wiki calibration, confirm on public
  held-out, and check the M1 fixture separately. Compare the canonical embedding
  tables byte for byte for both judged corpora before interpreting differences.
  No threshold tuning.
- Controlled 1k and 10k use the M2 seed and mutations, three fresh runs per
  backend, alternating backend order. Each measures sync, unchanged sync,
  incremental mutation, rebuild, index bytes, CPU, peak RSS and warm latency
  over 35 queries. Diagnostics are enabled for both arms so warm semantic timing
  includes ranking pre-gate neighbors and excludes report hydration. Controlled
  results establish machinery performance only.
- Promote only with identical judged results at 0.81, explained neighbor
  disagreements, at least 15% lower median warm end-to-end latency at 10k,
  and no more than 10% regression in median full sync, incremental sync,
  rebuild, peak RSS or on-disk bytes at either scale. No decrease in precision,
  new false abstentions or platform requirement for the default CLI.

## Implementation and packaging

The optional `nqt-bench/sqlite-vec` Cargo feature statically links the pinned
extension to bundled SQLite. There is no loadable library or external download
at runtime. The default CLI build does not depend on it. The extension requires
a little-endian host for the existing f32 blob encoding. Linux x86-64 is the
measurement target; macOS and Windows builds and runtime behavior are untested.

The experiment keeps the canonical embedding table and mirrors vector rows
into `vec0` with SQLite triggers in the same file transactions. The mirror
therefore incurs extra storage, write and rebuild costs. Indexes are tied to
the selected backend. Reopening an index with the other backend fails.
Nearest embeddings are grouped by passage before the final limit; when the KNN
boundary could hide a tied or better passage, the search expands or falls back
to the full sqlite-vec cosine scan. Ties at a backend's score precision use
ascending passage ID. Every result and diagnostic rank retains all locations.

Rust accumulates f64 dot products of normalized f32 values; sqlite-vec computes
f32 cosine distance, including recomputing the norms. Tiny score differences
and rounded ties are possible, especially for nearly equal neighbors or
scores close to 0.81.

## Evidence and decision

**Keep exact Rust as the default.** SQLite-vec passed the quality and latency
checks. At 10k it exceeded the frozen 10% cost limit for incremental sync
(+12.9%) and rebuild (+10.4%). Index growth was just within the limit. Keep
sqlite-vec available for benchmarks; reopen promotion if a variant reduces
those write costs and meets the same checks.

The judged indexes contained byte-identical canonical vectors (273 public-wiki,
17 fixture). At 0.81, both backends returned the same results and scores, with
the same pre-gate and admitted candidate ranks in all 82 cases. The controlled
comparisons also matched on all 35 cases in each run at both scales.
The maximum shared-neighbor score drift was `1.05e-6` on judged data and
`1.35e-6` on controlled data, consistent with the f32/f64 difference described
above. It changed no observed ranks or admissions.

| Judged set (both backends) | Rank-1 | Precision@3 | Byte-weighted precision | Coverage / span recall | NDCG | Missed | False abstentions | False positives |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Public calibration | 13/29 | 0.241 | 0.01542 | 0.690 | 0.714 | 9/29 | 1/29 | 5/6 |
| Public held-out | 8/21 | 0.222 | 0.01219 | 0.762 | 0.176 | 5/21 | 0/21 | 2/2 |
| M1 fixture | 14/20 | 0.233 | 0.11652 | 0.700 | — | 6/20 | 2/20 | 2/4 |

Controlled medians, from three fresh runs per backend at each scale and 35
queries per run. See the [measurement log](m3-measurements.md#runs) for the raw
reports, per-slice results, and min/median/max summaries.

| Metric | 1k Rust → sqlite-vec | 10k Rust → sqlite-vec |
|---|---:|---:|
| Warm end-to-end query | 28.0 → 11.3 ms (−59.5%) | 135.7 → 36.2 ms (−73.3%) |
| Warm end-to-end p95 | 52.5 → 37.0 ms | 257.0 → 204.3 ms |
| Warm semantic search | 20.6 → 4.7 ms | 122.5 → 28.3 ms |
| Full sync | 25.73 → 25.10 s (−2.5%) | 262.65 → 271.98 s (+3.6%) |
| Incremental sync | 0.513 → 0.552 s (+7.6%) | 4.138 → 4.673 s (+12.9%) |
| Rebuild | 28.93 → 29.43 s (+1.7%) | 248.13 → 273.98 s (+10.4%) |
| Fresh index size | 16.27 → 17.82 MiB (+9.5%) | 156.38 → 171.64 MiB (+9.8%) |
| Peak RSS | 31.84 → 32.73 MiB (+2.8%) | 45.32 → 45.33 MiB (<0.1%) |
| Whole-run wall / CPU | 56.47 → 55.87 s / 10.13 → 10.84 s | 521.58 → 553.18 s / 97.40 → 107.12 s |

The loader held 1.82 MiB of source text at 1k and 17.49 MiB at 10k in both
arms; RSS also includes runtime and benchmark allocations. One 10k Rust
incremental run took 12.47 s versus 4.13–4.14 s for its other two runs. The
decision uses the frozen medians. Rebuild ranges did not overlap at 10k
(247.6–254.6 s Rust, 268.1–286.6 s sqlite-vec).
No ADR was needed for the benchmark-only feature.

## Cold-process queries

On prebuilt public-wiki indexes, sqlite-vec cut median semantic search from
4.58 ms to 4.09 ms. That did not translate into a clear cold-query speedup:
median first-query time was 6.938 s for Rust and 6.915 s for sqlite-vec, with
about 5.53 s spent on model initialization in both. The paired first-query
difference (sqlite-vec minus Rust) ranged from −266 to +170 ms, median −47 ms.
Whole benchmark process medians were 7.520 s and 7.495 s respectively,
including setup and reporting.

Six held-out queries ran serially, one query per fresh process with alternating
backend order, the same release benchmark and pinned model, and two workers.
All paired results matched. Neither arm synced or rebuilt an index. OS page
caches were not controlled. Raw reports and reproduction commands:
`/tmp/opencode/m3-cold-query/run-02/` and `/tmp/opencode/m3-cold-query/README.md`.
