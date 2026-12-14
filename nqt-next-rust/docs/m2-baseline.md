# M2 handoff: reproducible evaluation

M2 produced the calibrated relevance gate ([m2-calibration.md](m2-calibration.md)),
the scale and resource measurements ([m2-measurements.md](m2-measurements.md)),
and the public dataset ([datasets/public-wiki](datasets/public-wiki/README.md)).
This document is the M2 handoff: how to reproduce every report, the baseline
numbers, the thresholds with their frozen decision rules, the comparison
criteria for M3, and the prioritized experiments. The M1 machine baseline and
fixture reference stay in [m1-baseline.md](m1-baseline.md).

## Reproduce the M2 reports

Run from `nqt-next-rust/`. Prerequisites: stable Rust toolchain and a C
compiler for bundled SQLite; Node ≥ 22 for the scripts; release binaries via
`cargo build --locked --release --workspace`. The pinned model assets (three
files, revision `614241f622f53c4eeff9890bdc4f31cfecc418b3`) live in one
directory and are digest-verified on every load:

```sh
export NQT_MODEL_DIR=/tmp/opencode/m2-model
mkdir -p "$NQT_MODEL_DIR"
revision=614241f622f53c4eeff9890bdc4f31cfecc418b3
for file in config.json tokenizer.json model.safetensors; do
  curl --fail --location \
    "https://huggingface.co/intfloat/multilingual-e5-small/resolve/$revision/$file" \
    --output "$NQT_MODEL_DIR/$file"
done
```

Runtime envelope on the reference laptop (i7-8665U, 2 workers): a
public-dataset bench invocation is ~9 min (full sync 504–554 s plus queries;
~9 min per held-out run); a real-model full index or explicit rebuild at the
1k scale is ~32 min; a 100k controlled bench invocation is ~95 min, with the
I/fsync-bound full-sync (~44 min) and rebuild (~48 min) phases inside it.
Keep the machine quiet during timed runs.

**Dataset regeneration and validation** (committed data is the evaluation
source of truth; regeneration re-fetches only the pinned revisions):

```sh
node scripts/prepare-public-wiki.mjs --validate   # offline consistency check
node scripts/prepare-public-wiki.mjs              # regenerate (network)
```

**Calibration sweep and aggregation** (12 thresholds, one bench invocation
each; the gate override is read per query, so no rebuilds):

```sh
mkdir -p /tmp/opencode/m2-cal2
for t in 0.70 0.72 0.74 0.76 0.78 0.80 0.82 0.84 0.86 0.88 0.90 0.92; do
  NQT_MIN_COSINE=$t target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
    --dataset datasets/public-wiki --set calibration \
    --out /tmp/opencode/m2-cal2/cal-$t.json
done
node scripts/calibrate-thresholds.mjs /tmp/opencode/m2-cal2
```

**Held-out promotion A/B at the frozen threshold and the previous default,
plus variance repeats** (the held-out set ran once at each of 0.84 and 0.81
for the promotion rule, then five more identical repeats at 0.84):

```sh
NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset datasets/public-wiki --set held-out \
  --out /tmp/opencode/m2-cal2/held-0.84.json
NQT_MIN_COSINE=0.81 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset datasets/public-wiki --set held-out \
  --out /tmp/opencode/m2-cal2/held-0.81.json
for r in 2 3 4 5 6; do
  NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
    --dataset datasets/public-wiki --set held-out \
    --out /tmp/opencode/m2-cal2/held-0.84-r$r.json
done
node scripts/calibrate-thresholds.mjs /tmp/opencode/m2-cal2/held-0.84*.json --variance
```

**Scale corpora** (deterministic; seed `20261213 + scale`, byte-identical
regeneration; 100 files per directory above 10k files):

```sh
for scale in 1000 10000 100000; do
  node scripts/scale-corpus.mjs --scale "$scale" --out "/tmp/opencode/m2-scale/$scale"
  node scripts/scale-corpus.mjs --scale "$scale" --validate
done
node scripts/scale-corpus.mjs --mutate /tmp/opencode/m2-scale/1000  # planned edits, once
```

**Real-model CLI runs at the 1k "measure" scale** (part A of
m2-measurements.md: full index, unchanged sync, mutation re-sync and explicit
rebuild, ×3 each; then cold CLI queries, 5 landmark cases from `cases.json` ×
3 fresh-process samples each):

```sh
nqt=target/release/nqt
root=/tmp/opencode/m2-scale/1000/corpus
for r in 1 2 3; do
  /usr/bin/time -f "full r$r: %e s wall, %U s user, %S s system, %M KiB RSS" \
    "$nqt" index --root "$root" --index-dir "/tmp/opencode/m2-measure/indexes/a-full-r$r" \
    --model-dir "$NQT_MODEL_DIR" --offline > "a-full-r$r.json"
done
/usr/bin/time -f "cold query: %e s wall, %U s user, %S s system, %M KiB RSS" \
  "$nqt" query --root "$root" --index-dir /tmp/opencode/m2-measure/indexes/a-full-r1 \
  --model-dir "$NQT_MODEL_DIR" --offline --json --timings '<landmark query>'
```

**Controlled-embedder bench at 1k / 10k / 100k** (part B: full sync, unchanged
sync, 35 warm queries, mutation re-sync and explicit rebuild in one
invocation; ×3 at 1k and 10k, ×2 at 100k; the model directory is accepted and
unused):

```sh
TMPDIR=/tmp/opencode/m2-measure/tmp /usr/bin/time -f "%e s wall, %U s user, %S s system, %M KiB RSS" \
  target/release/nqt-bench /tmp/opencode/m2-model 2 --controlled-embedder \
  --dataset /tmp/opencode/m2-scale/<scale> \
  --out /tmp/opencode/m2-measure/raw/bench-<scale>-r<r>.json
```

The 100k measurements ran through a flattened copy of the corpus
(byte-identical file contents) because of the loader defect, since fixed; see
"Known gaps".

**Redacted private run** (private corpora stay local; `--redact` replaces
queries, passages, judgments and source paths with stable placeholders while
keeping every number and count):

```sh
target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset /path/to/private-dataset --redact --out /tmp/opencode/private-report.json
```

Standard gates: `cargo fmt --all --check`, `cargo clippy --locked --workspace
--all-targets -- -D warnings`, `cargo test --locked --workspace`, plus the
model-gated integration tests (`cargo test --locked --release --workspace --
--ignored` with `NQT_MODEL_DIR` set). Raw outputs are inventoried in the
m2-measurements.md appendix (`/tmp/opencode/m2-measure/`); the calibration
and held-out raw reports live in `/tmp/opencode/m2-cal2/`. The uncommitted
diffs recorded in the original M2 docs have since been committed as `440a4e2`
(gate override + calibration) and `edb5ea5` (controlled embedder); later
fixes landed as `f3564a5` (recursive corpus loading, 100k generation, sha2
swap) and `64e1aca` (hard-filter keys, redaction aliases, NDCG reporting).
The gate numbers in this document were re-derived on the corrected dataset
at `64e1aca` — see the deviation note in m2-calibration.md.

## Baseline reports

Machine: Intel Core i7-8665U, Linux x86-64, 32 GiB RAM, rustc 1.100.1,
CPU-only Candle f32, `multilingual-e5-small` (384 dims), workers = 2, engine
gate 0.81 for resource runs. Dataset `datasets/public-wiki`: 43 sources,
313,215 bytes, 280 chunk occurrences, 273 unique vectors; calibration 35
cases (29 answerable), held-out 23 (21 answerable). Full tables:
m2-calibration.md, m2-measurements.md.

**Quality, global, at the frozen threshold 0.84** (exit check: a
wrong passage in the right file fails, excessive context dilutes passage
precision; graded, duplicate and unanswerable cases scored against source
spans; ndcg is over fully graded answerable cases — 4 of 29 calibration, 2
of 21 held-out):

| metric | held-out | calibration |
|---|---:|---:|
| Rank-1 hit rate | 33.3% (7/21) | 44.8% (13/29) |
| Mean precision@3 | 0.206 | 0.230 |
| Byte-weighted passage precision | 0.013 | 0.018 |
| Mean answer coverage / span recall | 0.667 / 0.667 | 0.611 / 0.609 |
| Mean NDCG (fully graded cases) | 0.176 | 0.772 |
| False abstentions | 0/21 | 2/29 |
| Unanswerable with results (FP) | 1/2 | 4/6 |
| Missed answerable | 7/21 | 11/29 |

**Quality, per slice, held-out at 0.84** (the calibration per-slice table in
m2-calibration.md has the same shape):

| slice | cases (answerable) | rank-1 | p@3 | bw-precision | coverage | span recall | false abst. | FP |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| en-to-cs | 4 (4) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 0 | 0 |
| cs-to-en | 4 (4) | 0.0% | 0.083 | 0.008 | 0.250 | 0.250 | 0 | 0 |
| mixed-language | 3 (3) | 33.3% | 0.222 | 0.020 | 1.000 | 1.000 | 0 | 0 |
| en | 4 (3) | 33.3% | 0.333 | 0.027 | 1.000 | 1.000 | 0 | 1 |
| cs | 4 (3) | 100.0% | 0.333 | 0.021 | 1.000 | 1.000 | 0 | 0 |
| normalization | 4 (4) | 50.0% | 0.333 | 0.020 | 1.000 | 1.000 | 0 | 0 |

Same-language and normalization slices generalize from calibration to
held-out (cs 100% rank-1 on both; normalization full coverage). Both
cross-language directions fail: en-to-cs 0% rank-1 at every threshold on
both sets (0% coverage held-out at 0.84; 0.250 at 0.81); cs-to-en 0% rank-1
on calibration at 0.84 (coverage 0, one false abstention) and 25% coverage
held-out.

**Scaling, controlled embedder** (medians; the 100k column is 2 samples, both
shown; ×3 repeats at 1k and 10k):

| metric | 1,000 | 10,000 | 100,000 |
|---|---:|---:|---|
| Full sync wall, s | 24.8 | 271.6 | 2,644.7 / 2,762.4 |
| Unchanged sync, ms | 49.7 | 447.1 | 3,473.6 / 3,522.6 |
| Mutation re-sync | 471.4 ms | 4,119.5 ms | 50.0 / 54.5 s |
| Explicit rebuild, s | 28.1 | 283.8 | 2,865.1 / 2,887.7 |
| Peak RSS, MiB | 17.1 | 36.7 | 237.4 / 237.6 |
| Corpus text in loader RAM, MiB | 1.8 | 17.5 | 175.8 |
| Index size, MiB | 16.3 | 156.1 | 1,562.3 |
| Warm query median, ms | 27.3 | 130.1 | 1,084.1 / 1,109.2 |
| Warm query p95, ms | 54.2 | 255.3 | 2,565.8 / 2,578.8 |
| Full-sync throughput, files/s | 40.3 | 36.8 | 36.2 |
| Unique vectors (whole-file chunks) | 1,000 | 10,000 | 100,000 |

Verdict: the engine's memory stays roughly flat while the corpus scales 100×
(growth beyond ~20 MiB peak RSS is the bench harness's own in-memory corpus
copy); wall time and index size grow linearly (~36 files/s full-sync
throughput at every scale, ~16 KiB of index per vector). Sync is I/fsync-bound
(100k CPU ≈ 18% of wall). Incremental re-sync re-embeds ~1.1% of inputs at
every scale; moves reuse embeddings with no inference.

**Model-bound vs machinery-bound, same 1k corpus, both paths** (part C):

| stage (1,000 files) | real model (CLI) | machinery (controlled) | model share |
|---|---:|---:|---:|
| Full sync | 1,933.8 s | 24.8 s | ~98.7% |
| Unchanged sync | 0.08 s | 0.050 s | 0% (both model-free) |
| Mutation re-sync | 24.0 s | 0.47 s | ~98% |
| Explicit rebuild | 1,906.5 s | 28.1 s | ~98.5% |
| Cold CLI query vs warm bench query | 7.3 s | 0.027 s | ~75–80% (model init) |
| Peak RSS | 1,188 MiB | 17.1 MiB | model ≈ 1,171 MiB |

Real-model context at 1k: cold CLI query 7.3 s median with model init ≈ 5.4 s;
semantic scan 27–30 ms over 3,646 vectors, lexical 3 ms, ranking ≤ 1 ms;
index 21.8 MiB for 1.9 MB of Markdown (≈ 6.3 KB/vector); ≈ 1.9 vectors/s
embedding throughput. No-change sync never initializes the model (~80 ms,
~10 MiB RSS).

## Thresholds

- **Engine default: 0.81 — unchanged; the 0.84 promotion fired on held-out
  but was vetoed by the regression fixture.** The held-out A/B pre-declared
  below was run at build revision `64e1aca` on the corrected dataset and its
  rule fired: held-out byte-weighted passage precision 0.013469 at 0.84 vs
  0.012193 at 0.81 (+10.5% relative), false abstentions 0 vs 0, unanswerable
  FPs 1 vs 2; accepted cost rank-1 7/21 vs 8/21, mean coverage 0.667 vs
  0.762. Before shipping, the new default was checked against the M1
  regression fixture, where 0.84 regresses: false abstentions 2/20 → **7/20**
  (including `hosting-cost`, the PRD flagship query), missed 6/20 → 8/20
  (precision improves 11.7% → 21.0%; `fixture-default-0.84.json` in
  `/tmp/opencode/m2-cal2/`). The pre-declared rule never consulted that
  second set. **`DEFAULT_MIN_COSINE` stays 0.81**; 0.84 remains the confirmed
  held-out candidate, and re-evaluation moves to M3 together with the
  single-global-threshold question (a threshold calibrated on one corpus
  need not transfer to another). The M1 fixture run at 0.81 reproduces the
  M1 baseline shape exactly (m2-calibration.md), so the regression anchor is
  intact.
- **How 0.84 was frozen (re-derived on corrected data):** chosen by a
  decision rule declared before any held-out run: admissible = false
  abstentions ≤ 2 of 29 on calibration; among admissible, maximize
  byte-weighted passage precision, tie-break by mean p@3 then rank-1. On the
  corrected dataset (hard filters live, `64e1aca`) 0.84 is again the
  precision maximum in the admissible band 0.70–0.84 (0.017839; 0.82 is
  0.016489; 0.86 is fractionally higher at 0.018064 but dominated: 4 false
  abstentions, rank-1 down to 11/29, p@3 collapsed to 0.195). Versus 0.82 it
  costs one abstention and ~0.07 coverage and buys +8.2% relative passage
  precision and one fewer unanswerable FP (4 vs 5). The original freeze had
  derived the same 0.84 from runs where the three require-filters were inert
  (see the deviation note in m2-calibration.md). The override
  `NQT_MIN_COSINE` is read per query; invalid values fail loudly.
- **The promotion A/B — run, rule met on held-out, promotion withheld:**
  held-out at both thresholds (`NQT_MIN_COSINE=0.84` and `=0.81`, `--set
  held-out`, same build), decision rule declared in advance: *promote 0.84
  to the engine default only if held-out byte-weighted passage precision
  over answerable cases is higher at 0.84 than at 0.81, AND false
  abstentions at 0.84 do not exceed those at 0.81, AND unanswerable false
  positives at 0.84 do not exceed those at 0.81.* Outcome: 0.013469 vs
  0.012193 (promote), 0 vs 0 (promote), 1 vs 2 (promote) — all three
  conditions met (`held-0.84.json`, `held-0.81.json` in
  `/tmp/opencode/m2-cal2/`). Promotion was then checked against the M1
  regression fixture and vetoed there (false abstentions 7/20 at 0.84 vs
  2/20 at 0.81, including the flagship `hosting-cost` case) — see
  Thresholds above. Comparison criteria below gain the corresponding clause:
  no default change may increase false abstentions beyond tolerance on
  EITHER evaluation set. Quality is deterministic (below), so one run per
  threshold on the same index decided each set.

## Comparison criteria

Operational rules for any future A/B comparison, derived from measured
variance:

- **Quality is deterministic for fixed inputs.** Six identical held-out runs
  asserted byte-identical per-case scores and results (text, locations,
  order). Any quality delta of any size is a real regression or improvement —
  never noise. A delta only counts under the frozen protocol: define cutoffs,
  span/overlap rules and the case set before comparing, and freeze them for
  the comparison (benchmarking.md).
- **Latency: report min/median/max over ≥ 3 runs (≥ 5 samples for query
  latency); compare medians.** Measured noise: per-case elapsed spread
  (max−min)/min has medians 14.4% / 12.6% / 2.0% at 1k / 10k / 100k, worst
  43.6% / 30.5% / 10.4%; treat ≈ ±5% on medians and ≈ ±15% on individual
  cases as noise. At 100k, r1-vs-r2 stage times agree within 0.5–9% —
  stage-time deltas inside that spread are not evidence. Reference: warm
  engine queries on public-wiki, per-case medians 55.7–92.9 ms (overall
  median 70.2 ms), max 59.1–103.5 ms across 6 held-out runs (different
  corpus and query set than the scale-template runs above; never compare
  medians across corpora).
- **Resource: compare peak RSS and index bytes at like-for-like scale and
  embedder.** The model contributes ≈ 1.19 GiB peak RSS on its own; never read
  corpus scaling out of a real-model run. The bench harness holds ~1.3× the
  corpus text in RAM via the dataset loader (175.8 MiB at 100k) — an engine
  RSS claim needs the loader's copy subtracted or a streaming loader.
- **Adoption is precision-first.** No change is adopted that lowers held-out
  passage precision at the frozen cutoffs without explicit justification, and
  no engine default changes unless false abstentions stay within tolerance on
  BOTH evaluation sets (the public held-out set and the M1 regression
  fixture) — the withheld 0.84 promotion is the worked example. Quality and
  resource trade-offs are reported together (wall, CPU, RSS, index size,
  throughput); one factor changes at a time; regressions and inconclusive
  runs are reported; record why a default changed or stayed.
- **Scoping limits on any comparison:** 100k repeats are capped at 2 (a ~95
  min invocation with I/fsync-bound phases); no quality claim ever comes from
  a controlled-embedder run; private text stays out of shared artifacts.

## Prioritized M3 experiments

Ranked with measured gap, expected mechanism and validating comparison. Per
the roadmap, the exact-Rust vs `sqlite-vec` comparison runs first in M3; the
quality experiments follow in gap order.

1. **Exact Rust search vs sqlite-vec** (roadmap-mandated first M3
   comparison). Gap: no backend-alternative evidence exists yet; M2's
   repeatable-measurement infrastructure was its prerequisite and is now
   satisfied. Mechanism: a sqlite-vec virtual table behind the same engine
   interface, identical vectors and filters. Comparison: nearest-neighbor
   agreement (any disagreement is real — quality is deterministic), warm query
   latency medians against the ±5% band, ingest cost, index size and peak RSS
   at 1k/10k, per benchmarking.md.
2. **Cross-language retrieval en↔cs** — the largest quality gap. Gap:
   en-to-cs 0% rank-1 at every threshold on both sets (calibration coverage
   0.200 below 0.84 and 0.000 at the frozen point; held-out 0.000 at 0.84,
   0.250 at the 0.81 A/B arm — the gate's tail, not a hit);
   cs-to-en 0% rank-1 on calibration at 0.84, 25% coverage held-out
   (m2-calibration.md per-slice tables). Mechanism candidates: a
   bigger/multilingual model (ties into the backend/model comparison),
   translation pre-processing, per-direction handling, neural reranking.
   Comparison: calibration set to tune, held-out to confirm, frozen cutoffs;
   any en-to-cs rank-1/coverage gain is real; watch false abstentions and
   unanswerable FPs under the precision-first adoption rule.
3. **Unanswerable false positives via the lexical-evidence path.** Gap: 4/6
   calibration unanswerable cases return results at every threshold down to
   0.92 (`metro-pass-price`, `pilsner-annual-output`, `vltava-average-depth`,
   `pilsner-barrels-year`); the held-out FP (`castle-garden-tickets`) is the
   same class. Mechanism: evidence weighting (e.g. IDF-weighted lexical
   overlap) or a different abstention rule; gate calibration cannot fix it.
   Comparison: calibration sweep scoring FP count and false abstentions
   together as admissibility, held-out confirmation.
4. **Model-init cold latency and streaming model load.** Gap: model init is
   ≈ 5.4 s of every 7.3 s cold CLI query (77–80%); embedding is 97.7% of
   full-sync wall at 1k; the model still peaks ≈ 1.19 GiB (m1-baseline.md: the
   470 MB safetensors is hashed in memory and loaded from the buffer).
   Mechanism: streaming SHA-256 verification and load without the in-memory
   buffer; the backend/model comparison may compound the win. Comparison:
   cold CLI wall and peak RSS, min/median/max over ≥ 3 runs (≥ 5 query
   samples); unchanged sync must stay model-free (~10 MiB, 0 model
   initializations).
5. **Stream the bench dataset loader** (infra, not engine). Gap: the loader
   materializes the corpus in RAM (1.8 / 17.5 / 175.8 MiB at 1k / 10k / 100k)
   — the entire observed harness RSS growth beyond ~20 MiB
   (m2-measurements.md). Mechanism: stream sources through the loader instead
   of holding every text. Comparison: bench peak RSS at 10k/100k before and
   after, like-for-like; machinery-only, no quality effect.
6. **Gate threshold transfer (raised by the withheld promotion).** Gap: the
   0.84 candidate wins the pre-declared held-out A/B on public-wiki but
   regresses the M1 regression fixture to 7/20 false abstentions — one
   corpus's calibration does not transfer to another (Thresholds above).
   Mechanism candidates: per-corpus or per-slice calibration, an
   abstention rule that also weighs false abstentions, or a model change
   (experiment 2 may move every similarity). Comparison: re-run the frozen
   sweep + A/B protocol on BOTH evaluation sets with the amended rule (no
   false-abstention regression on either) before any default changes.

## Known gaps and machine limits

- macOS and Windows runtime behavior is unmeasured; every M2 measurement is
  the Linux x86-64 reference laptop. WebAssembly was not exercised beyond the
  M1 portable-core build check.
- No real-model index was built at 10k or 100k: at the measured ~1.9 vectors/s
  a 10k full index alone would take ~5 hours, and 100k was not attempted. The
  machinery was characterized with the controlled embedder instead; real-model
  behavior is measured at the 1k scale only.
- 100k controlled runs have 2 samples (scope decision): full-sync and rebuild
  phases take ~44–48 min each (I/fsync-bound), so one invocation runs ~95
  min, and both phases exceeded the ~45-minute guidance while being allowed to
  finish. r1 vs r2 stage times agree within 0.5–9%; repeat counts reflect run
  cost, not instability.
- Private-corpus support is demonstrated by the `--redact` machinery, its
  unit tests, and a redaction smoke run on the public dataset itself
  (ids/slices/dataset name aliased, grades and counts intact;
  m2-calibration.md); redaction on real private text remains untested, and
  no private report is committed.
- The gate threshold is not recorded inside bench report JSONs; provenance is
  the file naming (`cal-<t>.json`) plus m2-calibration.md.
- Byte-weighted passage precision is structurally low (~1.3–1.8% measured):
  returned chunks carry full-paragraph context while judged spans are
  sentence-sized. Pipeline comparisons (chunking, context expansion) will
  move it far more than the gate does.
- Cross-language en↔cs retrieval fails at any gate setting (open; M3
  experiment 2).
- Resolved during M2, after the m2-measurements runs: the two upstream defects
  found by WS5b — the non-recursive dataset loader (`read_corpus` in
   `crates/nqt-core/src/dataset.rs` reading `corpus/` top-level only) and
   `scripts/scale-corpus.mjs` failing at `--scale 100000` (missing `mkdir`
   before nested writes, leaving a stub the generator's guard refuses to
   overwrite) — were fixed in their owning files. The workarounds recorded in
   m2-measurements.md (a flattened 100k corpus copy via `flatten-100k.mjs`; a
   patched scratch generator) are no longer needed. Also resolved: the
   hand-rolled SHA-256 in the controlled embedder was swapped for the
   workspace's `sha2` crate (`f3564a5`), and the public dataset's three
   require-filter cases were repaired so the hard filters actually apply
   (`64e1aca`) — after which every gate number in this document was
   re-derived (m2-calibration.md deviation note).
- Raw measurement files (reports, `/usr/bin/time` lines, summaries, helper
  scripts, corpora) are inventoried in the m2-measurements.md appendix.
