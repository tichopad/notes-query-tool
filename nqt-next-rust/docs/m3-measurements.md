# M3 measurement log

## WS0 protocol

Use the pinned multilingual-e5-small weights, tokenizer, two CPU workers,
release build, the checked-in public-wiki dataset and M1 fixture. Reproduce
the M2 held-out results at the actual 0.81 default, and at 0.84 as a separate
candidate. Recheck the 12-point calibration sweep and the fixture at both
thresholds. After one fresh sync, reuse the same compatible index to keep
query evaluation separate from index construction. Two public held-out runs
at 0.81 must agree on every score, returned excerpt and location, including
semantic and lexical ranks when diagnostics are present. Check against the
archived M2 reports before running WS1.

Benchmark reports expose build revision, effective gate, asset digests, model,
tokenizer, chunking, runtime, precision, workers, backend, candidate limits
and ranking. Diagnostics report ranks for eligible passages before semantic
and lexical admission and counts/ranks after admission. Redacted reports keep
opaque source aliases and byte offsets. They omit raw text, paths and source
revision hashes.

## Reproduce

Run from `nqt-next-rust/`. Use the [M2 handoff](m2-baseline.md#reproduce-the-m2-reports)
to provision the pinned assets and verify the checked-in dataset. The existing
raw M2 calibration and quality reports are inputs to the reference check.
Use a new scratch directory, on the same filesystem for both backends.

```sh
cargo build --locked --release --workspace --features nqt-bench/sqlite-vec
export NQT_MODEL_DIR=/tmp/opencode/m2-model
export NQT_M2_REPORTS=/tmp/opencode/m2-cal2
scratch=/tmp/opencode/m3-runs
node scripts/run-vector-experiment.mjs "$scratch" reference
node scripts/run-vector-experiment.mjs "$scratch" scale-1000
node scripts/run-vector-experiment.mjs "$scratch" judged
node scripts/run-vector-experiment.mjs "$scratch" scale-10000
```

`compare-reports.mjs BASELINE VARIANT` reports aggregate, per-slice and per-case
differences. `--require-identical` exits unsuccessfully if the deterministic
results, scores or candidate lists (when both have them) differ.

## Runs

- Linux x86-64, Intel i7-8665U, 4 cores/8 threads, 32 GiB RAM.
- `prepare-public-wiki.mjs --validate` passed: 43 files, 313,215 bytes, 35
  calibration cases and 23 held-out cases.
- All three files in `/tmp/opencode/m2-model` match the pinned SHA-256 digests.
- Pre-change release (`df3d2725c78caaadcef142ee947cf5476cd400be`, Rust 1.100.1):
  held-out at 0.81 reproduced every M2 result and score. Rank-1 8/21, mean
  precision@3 0.222, byte-weighted precision 0.012193, mean coverage and
  span recall 0.762, mean NDCG 0.176 (two graded cases), false abstentions
  0/21, false positives 2/2. Counts matched: 280 chunks, 273 unique vectors,
  3,780,608 index bytes. Keep the timings in the raw report for diagnosis:
  development builds overlapped part of this run, so it is a quality anchor
  only. A redundant fresh-index follow-up was stopped in favor of the
  harness's reference sweep with index reuse.
- Pre-change raw report and comparison:
  `/tmp/opencode/m3-reference/held-out-0.81.json` and
  `/tmp/opencode/m3-reference/m2-held-0.81.diff.json`.
- Serial job `nqt-m3-experiment` runs verification, `reference`, `scale-1000`,
  `judged`, then `scale-10000`. It exited successfully; all four phase
  directories have a `complete` marker. Reports, comparison JSON, `/usr/bin/time`
  samples (wall, user CPU, system CPU in seconds, peak RSS in KiB) and index
  data are under `/tmp/opencode/m3-runs/<phase>/`. A `complete` file marks
  successful phases. Resume at the first phase without it; inspect the
  process log and preserve any partial phase directory before rerunning it
  with the same release binary. The binary SHA-256 is recorded in
  `reference/bench.sha256`.
- WS0 passed: fresh and reused held-out runs at 0.81 had identical scores,
  results, and candidate diagnostics. All 16 archived M2 comparisons
  matched (12 calibration points, two held-out thresholds, and two fixture
  thresholds). The fresh public index took 522.65 s; the reused run reported
  no sync timing. At 0.84 the fixture again produced 7/20 false abstentions,
  compared with 2/20 at the default 0.81.
- WS1 raw summary: `scale-1000/resources.json` and `scale-10000/resources.json`
  contain min/median/max for each resource metric, including throughput.
  `repeat-*.diff.json` pairs the controlled results and `judged/*.diff.json`
  records each judged comparison by aggregate, slice and case.
  `judged/*.vectors.json` records the byte-identity checks. See
  [the decision](m3-vector-search.md#evidence-and-decision).
- Rust Clippy passed with and without sqlite-vec, and workspace tests with it
  passed, including index compatibility, redaction and backend lifecycle
  tests. The release tests with the pinned model passed. Root
  `pnpm run fix && pnpm run check` stopped at two existing
  `noAssignInExpressions` errors in `scripts/prepare-public-wiki.mjs`;
  both new scripts pass targeted Biome checks.

## WS2 — FP32 inference

See [the inference report](m3-inference.md) for frozen inputs, asset and
embedding equivalence, quality and resource results, GPU selection and
fallback, and reproduction commands. Raw ORT 1.31.0 runs, reports, diffs
and `/usr/bin/time` samples are under `/tmp/opencode/m3-inference/runs131/`.
The earlier ORT 1.24.2 CPU comparison and unsuccessful GPU probes are
preserved alongside them. No model or ranking default changes in WS2.

## WS3 — Models and quantization

[Protocol, asset pins, commands and quality results](m3-inference.md#ws3--frozen-model-comparison).
Use `/tmp/opencode/m3-models/final/` for the WS3 run on the i7-8665U with
32 GiB RAM, Linux x86-64, Rust 1.100.1, the release profile, ORT 1.31.0
CPU and two inference workers. The tests and first downloads were separate
from the repeated fixture timings. First downloads were not timed.

- `cal-*.json` contains the fixed-gate and frozen-gate calibration reports.
  `sweep-*.json` contains aggregate scores at the extra gates and
  `finalists.json` records selections. `wiki-*-index/` holds reusable
  indexes. The first base attempt failed because the upstream graph omits
  `token_type_ids`; `first-base-attempt/` has that log and incomplete index.
  The rebuilt loader supplies segment IDs only when the graph declares them.
- Candle, ONNX-small FP32 and small INT8 were screened before that base fix,
  at base revision `756d210` plus the WS3 changes (`nqt-bench` SHA-256
  `84ac7c3525b23cf2c168f827345f9e1b26dde2d92eb60db60f4f6d35f3eeb721`).
  The resumed run uses `nqt-bench`
  `1c32c4ad33350bb4bd65e04dc2ccc4560a9bd3cc8cc9106d1d44fca3473b4367` and
  `nqt` `76927098954e4a25e615ef697c9141bfc0aea114cc0ee3629b29286e315a2003`.
  The fix still supplies `token_type_ids` to both E5-small graphs.
- `held-*.json` and `fixture-*.json` are confirmation reports.
  `resource-*.json` and `cold-*` hold fresh fixture resource runs and cold
  process samples. Sibling `.time` files record wall/user/system seconds
  and peak KiB RSS. Single-run public fresh builds overlapped validation
  work; use the serial fresh fixture repeats for resource comparisons.
  All 21 resource runs and 42 cold queries completed. `summary.md` is the
  local aggregation. No WS3 1k run qualified under the frozen criteria.
- The raw initializer audits and the local aggregation helper are one
  directory up. `*.diff.json` compares per-case output and candidates;
  `*.judgment-deltas.json` records the first relevant rank before and after
  each gate and the lexical and returned evidence for changed judgments.
Rust formatting, Clippy and workspace tests passed with default and all
features. The pinned-model tests and public-wiki validation passed. The
root `pnpm run fix` still stopped at the two existing `noAssignInExpressions`
errors in `scripts/prepare-public-wiki.mjs`.

## WS5 — Fusion and abstention

See the [diagnosis, frozen protocol, results and decision](m3-retrieval.md#ws5--frozen-fusion-and-abstention-comparison).
Raw reports, diffs, sweeps, the pinned binary digest and GNU time
samples are under `/tmp/opencode/m3-fusion/`. All runs are query-only
on the reused WS0/WS4 reference index at
`/tmp/opencode/m3-runs/reference/wiki-index` (fusion and admission are
query-time; the index configuration is unchanged). Screen
2026-12-14, confirmation 2026-12-15, serial on the reference laptop.

- `reference-check.json`: the reference arm at 0.81 is byte-identical
  to the WS4 calibration report (results, scores, candidate lists).
- Screen: 6 arms × (calibration + 12-gate sweep), ~10 s/~41 s wall,
  warm medians 67–76 ms (34 samples), peak RSS ~1,188 MiB. No
  resource signal; quality-only comparisons.
- `screen.json` holds per-arm aggregates and M2-rule gate picks;
  `finalists.json` froze `idf-7`@0.84, `idf-10`@0.82, `idf-13`@0.82
  before any held-out run. `decision-*.json` records the fixture veto
  for all three (false abstentions 2→10/5/5).
- Verification: fmt, Clippy `-D warnings`, workspace tests, and the
  pinned-model release tests all pass; root `pnpm run fix && pnpm run
  check` stops at the two pre-existing `noAssignInExpressions` errors
  in `scripts/prepare-public-wiki.mjs`.

Outcome: no arm promoted. Reference retained (equal-weight RRF,
lexical-evidence admission, gate 0.81). Candidate recall for WS6:
27/29 at semantic depth 20, 29/29 at 50; the nine missed calibration
cases are admission-gated, not rank-gated.

## WS4 — Chunking and passage precision

See the [frozen protocol, commands and run log](m3-retrieval.md#ws4--frozen-chunking-comparison).
Raw reports, comparisons, release binary digest and GNU time samples are
under `/tmp/opencode/m3-chunk/`. Calibration uses the public corpus at 0.81.
Keep the reused-reference screening timings separate from fresh indexing
and from serial fixture resource repeats.

Outcome: no arm promoted. The 256-token budget was the only calibration
finalist (byte-weighted precision 1.542% → 2.633%, rank-1 13 → 17) but
failed held-out confirmation (coverage 0.762 → 0.667, gate −5pp; losses
in both cross-language slices). The 128-token budget added a false
positive, overlap left precision flat, removing heading enrichment hurt
slightly, and sentence extraction collapsed coverage (−16.2pp). Chunk
counts: 280 reference → 507 (256) / 1,057 (128); index bytes grew at
most 7%. Three serial fixture builds per arm showed no resource
difference at fixture scale. The reference (512-token passages, heading
enrichment, no overlap) is retained.
