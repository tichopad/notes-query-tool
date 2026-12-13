# M2: relevance-gate calibration and held-out results

Workstream WS3 of M2 ("Reproducible evaluation"). The provisional semantic
relevance gate from M1 (`cosine >= 0.81` OR lexical evidence) is calibrated on
the `calibration` set of the committed public dataset, frozen, and then
evaluated once on the `held-out` set. The objective is precision-first: among
the first results (PRD solution statement), with recall and abstention
reported alongside.

**Outcome:** frozen gate threshold **0.84**; the engine default stays **0.81**
(rationale below).

## Method

- `nqt-bench` scores every case against source spans (`docs/benchmarking.md`
  protocol: UTF-8 byte offsets, rank = positive overlap with a judged span in
  the same source revision, early cutoff 3, duplicates credited once).
- Cutoffs and the decision rule were fixed before any held-out run. Only the
  `calibration` set informed the choice; `held-out` ran exactly once at the
  frozen threshold, then five more identical repeats for variance.
- **Decision rule (declared before the held-out run):** a threshold is
  admissible when answerable cases with wrongly empty results (false
  abstentions) stay at 2 or fewer of 29 (~7%) on calibration — a notes tool
  that returns nothing on an answerable question fails worst. Among
  admissible thresholds, maximize byte-weighted passage precision over
  answerable cases (share of returned text that overlaps a judgment; the
  PRD's passage-precision objective), tie-break by mean precision@3, then by
  rank-1 hit rate.

## Setup and provenance

```sh
# from nqt-next-rust/; stable Rust + C compiler for bundled SQLite
cargo build --locked --release -p nqt-bench

export NQT_MODEL_DIR=/tmp/opencode/m2-model
mkdir -p "$NQT_MODEL_DIR"
revision=614241f622f53c4eeff9890bdc4f31cfecc418b3
for file in config.json tokenizer.json model.safetensors; do
  curl --fail --location \
    "https://huggingface.co/intfloat/multilingual-e5-small/resolve/$revision/$file" \
    --output "$NQT_MODEL_DIR/$file"
done
```

- Model `intfloat/multilingual-e5-small` at revision `614241f622f53c4eeff9890`
  `bdc4f31cfecc418b3`; the three asset SHA-256 digests were checked with
  `sha256sum` against the values pinned in `crates/nqt-local/src/model.rs` and
  are re-verified on every model load (a mismatch fails the run loudly).
- Build revision: git `827bd47373eb983e080cee837e767779073bb4b5` plus the
  uncommitted WS3 diff (`crates/nqt-local/src/query.rs` gate override,
  `scripts/calibrate-thresholds.mjs`, this document). Release binary only
  (`debug_assertions: false` in every report).
- Machine: Intel Core i7-8665U (4 cores / 8 threads), Linux x86-64 kernel
  7.0.0-42-generic, 32 GiB RAM, rustc 1.100.1, CPU-only Candle f32, 384
  dimensions, 512-token budget, **workers=2** (M1 reference configuration).
- Ranking pipeline fixed from M1: exact cosine search and FTS5 nominate
  independently, RRF orders admitted candidates, gate admits
  `cosine >= threshold` OR lexical evidence.
- Dataset `datasets/public-wiki` (committed, offline): 43 sources, 313,215
  bytes, 46,897 words, 280 chunk occurrences, 273 unique vectors, 3.6 MiB
  index. Calibration: 35 cases (29 answerable, 6 unanswerable). Held-out:
  23 cases (21 answerable, 2 unanswerable). Slices: `cs`, `en`,
  `mixed-language` (same-language and cross-language paraphrase),
  `en-to-cs`, `cs-to-en` (cross-language), `normalization` (typos, missing
  diacritics, inflections).
- Per run (one threshold, one set): full sync 513–558 s, unchanged sync 3 ms,
  warm engine query median 68–74 ms, p95 86–107 ms.

## Gate threshold override

`MIN_COSINE` is no longer a private constant only. `crates/nqt-local/src/query.rs`
reads the environment variable `NQT_MIN_COSINE` for every query:

- unset → the frozen default `0.81` (M1 value, unchanged when nothing is set);
- a value parses as a number in `0.0..=1.0` (trimmed) → used as the gate
  threshold;
- anything else fails the query loudly (no silent fallback), so a mis-typed
  sweep point cannot masquerade as a result.

The override is read per query, so a sweep needs no rebuild. It is
deliberately not part of the index configuration or the bench report JSON:
it is a per-invocation calibration knob, carried by file names
(`cal-<t>.json`) and this document. Unit tests cover the default, accepted
values, and rejection of bad values.

## Calibration sweep

12 points, `0.70..=0.92` step `0.02`, one `nqt-bench` invocation each on
`--dataset datasets/public-wiki --set calibration`:

```sh
mkdir -p /tmp/opencode/m2-cal
for t in 0.70 0.72 0.74 0.76 0.78 0.80 0.82 0.84 0.86 0.88 0.90 0.92; do
  NQT_MIN_COSINE=$t target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
    --dataset datasets/public-wiki --set calibration \
    --out /tmp/opencode/m2-cal/cal-$t.json
done
node scripts/calibrate-thresholds.mjs /tmp/opencode/m2-cal
```

Metrics over the 29 answerable calibration cases unless noted. "bw-precision"
is byte-weighted passage precision; "FP" is unanswerable cases that returned
results.

| threshold | rank-1 | p@3 | bw-precision | coverage | span recall | MRR | false abstentions | FP |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.70 | 44.8% | 0.241 | 0.0110 | 0.680 | 0.678 | 0.557 | 0 | 6 |
| 0.72 | 44.8% | 0.241 | 0.0110 | 0.680 | 0.678 | 0.557 | 0 | 6 |
| 0.74 | 44.8% | 0.241 | 0.0110 | 0.680 | 0.678 | 0.557 | 0 | 6 |
| 0.76 | 44.8% | 0.230 | 0.0107 | 0.646 | 0.644 | 0.540 | 0 | 6 |
| 0.78 | 44.8% | 0.230 | 0.0114 | 0.646 | 0.644 | 0.540 | 1 | 6 |
| 0.80 | 44.8% | 0.230 | 0.0131 | 0.690 | 0.690 | 0.545 | 1 | 6 |
| 0.82 | 44.8% | 0.241 | 0.0149 | 0.680 | 0.678 | 0.553 | 1 | 5 |
| **0.84** | **44.8%** | **0.230** | **0.0159** | **0.611** | **0.609** | **0.534** | **2** | **4** |
| 0.86 | 37.9% | 0.195 | 0.0159 | 0.543 | 0.540 | 0.445 | 4 | 4 |
| 0.88 | 41.4% | 0.195 | 0.0153 | 0.517 | 0.517 | 0.454 | 4 | 4 |
| 0.90 | 44.8% | 0.172 | 0.0133 | 0.483 | 0.483 | 0.466 | 4 | 4 |
| 0.92 | 44.8% | 0.172 | 0.0133 | 0.483 | 0.483 | 0.466 | 4 | 4 |

Observations:

- Rank-1 is flat at 13/29 across almost the whole grid: the top result is
  either well above every threshold or absent. The gate prunes tail results,
  not the winner.
- Byte-weighted passage precision rises with the threshold up to 0.84
  (0.0109 → 0.0159) because junk tail results (which dilute returned bytes)
  disappear.
- False abstentions grow past 0.84: 2 at 0.84 (`espresso-caffeine`,
  `rur-play-author`), 4 from 0.86 up — the admissible band ends there.
- Four of the six unanswerable cases return results at every threshold down
  to 0.92 (`metro-pass-price`, `pilsner-annual-output`,
  `vltava-average-depth`, `pilsner-barrels-year`): their queries share rare
  terms with the corpus, so the **lexical-evidence half of the gate admits
  them regardless of the cosine threshold**. Gate calibration alone cannot
  remove these false positives; that needs evidence weighting or a different
  abstention rule (M3+).
- Cross-language retrieval is the dominant failure: `en-to-cs` never reaches
  rank-1 at any threshold; `cs-to-en` peaks at 20% coverage. The small model
  fails en→cs/cs→en on this corpus at any gate setting (matches the M1
  fixture finding).

### Frozen operating point: 0.84

Applying the declared rule: admissible thresholds are 0.70–0.84 (≤ 2 false
abstentions). The maximum byte-weighted passage precision among them is
0.0159 at 0.84 (0.86 has the same precision but 4 false abstentions, rank-1
down to 11/29 and p@3 collapsed — dominated). 0.84 costs one additional
abstention and ~0.07 coverage versus 0.82, and buys +6.7% relative passage
precision (0.0159 vs 0.0149) and one fewer unanswerable false positive
(4 vs 5). **Frozen: 0.84.** No held-out case was queried at any other
threshold.

## Held-out results at the frozen threshold

```sh
NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset datasets/public-wiki --set held-out \
  --out /tmp/opencode/m2-cal/held-0.84.json
```

Global (21 answerable, 2 unanswerable):

| metric | held-out | calibration (same threshold) |
|---|---:|---:|
| Rank-1 hit rate | 33.3% (7/21) | 44.8% |
| Mean precision@3 | 0.206 | 0.230 |
| Byte-weighted passage precision | 0.0135 | 0.0159 |
| Mean answer coverage | 0.667 | 0.611 |
| Mean span recall | 0.667 | 0.609 |
| Mean reciprocal rank | 0.478 | 0.534 |
| False abstentions | 0/21 | 2/29 |
| Unanswerable with results (FP) | 1/2 | 4/6 |
| Missed answerable | 7/21 | 11/29 |

Generalization is consistent with calibration: no abstention regression, the
one unanswerable held-out FP (`castle-garden-tickets`) is again a
lexical-evidence case, and held-out coverage/recall land between the
calibration values of neighboring thresholds.

### Per language / slice, held-out

| slice | cases (answerable) | rank-1 | p@3 | bw-precision | coverage | span recall | false abstentions | FP |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| en-to-cs | 4 (4) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 0 | 0 |
| cs-to-en | 4 (4) | 0.0% | 0.083 | 0.008 | 0.250 | 0.250 | 0 | 0 |
| mixed-language | 3 (3) | 33.3% | 0.222 | 0.020 | 1.000 | 1.000 | 0 | 0 |
| en | 4 (3) | 33.3% | 0.333 | 0.027 | 1.000 | 1.000 | 0 | 1 |
| cs | 4 (3) | 100.0% | 0.333 | 0.021 | 1.000 | 1.000 | 0 | 0 |
| normalization | 4 (4) | 50.0% | 0.333 | 0.020 | 1.000 | 1.000 | 0 | 0 |

### Per language / slice, calibration (same threshold, for reference)

| slice | cases (answerable) | rank-1 | p@3 | bw-precision | coverage | span recall | false abstentions | FP |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| en-to-cs | 6 (5) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 0 | 1 |
| cs-to-en | 6 (5) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 1 | 1 |
| mixed-language | 5 (4) | 75.0% | 0.333 | 0.029 | 1.000 | 1.000 | 0 | 1 |
| en | 6 (5) | 40.0% | 0.400 | 0.016 | 1.000 | 1.000 | 0 | 1 |
| cs | 6 (5) | 100.0% | 0.400 | 0.067 | 0.947 | 0.933 | 0 | 0 |
| normalization | 6 (5) | 60.0% | 0.267 | 0.018 | 0.800 | 0.800 | 1 | 0 |

Highlights: same-language `cs` is perfect at rank-1 on both sets and `en`
holds coverage 1.0 with the FP being one lexical-evidence case;
`normalization` (typos, missing diacritics, inflections) generalizes well
(50% rank-1, full coverage). Both cross-language directions fail outright
(`en-to-cs` 0% everywhere on both sets; `cs-to-en` 25% coverage held-out) —
this is a model-capability gap, not a gate artifact, and is the top-priority
signal for M3 experiments (bigger/multilingual model, translation, reranking).

## Variance across repeats

Five additional identical held-out runs at the frozen threshold
(`held-0.84-r2..r6.json`, ~9.3 min wall each):

```sh
for r in 2 3 4 5 6; do
  NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
    --dataset datasets/public-wiki --set held-out \
    --out /tmp/opencode/m2-cal/held-0.84-r$r.json
done
node scripts/calibrate-thresholds.mjs /tmp/opencode/m2-cal/held-0.84*.json --variance
```

Per-case `elapsed_ms` spread over the 6 runs (initial + 5 repeats, 23 cases;
warm engine, same index, model loaded once per run):

| statistic | value |
|---|---:|
| per-case min | 49.9 – 84.5 ms |
| per-case median (range) | 53.2 – 87.5 ms; overall median 71.5 ms |
| per-case max | 64.0 – 122.4 ms |
| per-case max/median ratio | median 1.30, worst 2.07 |

**Quality identical across repeats: YES** — the script asserts, per case, that
every `score` field and every returned result (text, locations, order) is
byte-identical across all 6 reports. The pipeline is deterministic on a fixed
index, so any quality change between runs is a real regression or
improvement, never noise.

Comparison criteria for M3 can therefore use: quality metrics are treated as
deterministic (any change is a real regression/improvement), and latency
comparisons use per-case median elapsed_ms with the observed spread as the
noise band.

## M1 fixture sanity at the default threshold

```sh
target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --out /tmp/opencode/m2-cal/m1-fixture-default.json
```

The embedded handcrafted fixture, run with no override (gate 0.81), reproduces
the M1 baseline shape exactly:

| metric | M1 baseline | this run |
|---|---:|---:|
| Rank-1 hit rate | 14/20 | 14/20 |
| Mean answer coverage / span recall | 70% / 70% | 0.700 / 0.700 |
| Byte-weighted passage precision | 11.7% | 0.1165 |
| Missed answerable | 6/20 | 6/20 (same case ids) |
| False abstentions | 2/20 | 2/20 (`outage-communications`, `exclude-other-section`) |
| Unanswerable with results | 2/4 | 2/4 (`nearby-missing`, `other-access`) |

Corpus counts also match (13 sources, 5,291 bytes, 18 chunk occurrences, 17
unique vectors). The M1 regression reference is intact under the refactor.

## Engine default: keep 0.81

**Recommendation: do not change the default now.** The frozen candidate 0.84
beat the default's calibration bracket (0.80/0.82) on passage precision and
false positives, and held-out at 0.84 showed no abstention cost — but the
held-out set was evaluated only at 0.84. A default change needs held-out
evidence for the comparison itself (0.81 vs 0.84 on held-out), which the
freeze protocol intentionally excludes from this workstream. With 21 held-out
answerable cases, a +6.7% relative passage-precision difference (0.0159 vs
0.0149) is also small in absolute terms and not worth shifting the M1
regression baseline on its own. Record: **0.84 is the confirmed candidate**;
one held-out A/B run in a later session (both thresholds, `--set held-out`)
can promote it, together with any M3 pipeline changes that may shift the
optimum anyway.

## Verification

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
NQT_MODEL_DIR="$NQT_MODEL_DIR" cargo test --locked --release --workspace -- --ignored
```

All green at the build revision: the workspace tests include five new gate
tests (default stays 0.81; trimmed values in `0.0..=1.0` parse; empty,
non-numeric, out-of-range, `NaN`/`inf` overrides are rejected; unset keeps
the default). Both `#[ignore]` integration tests requiring the pinned model
assets pass with the override in place:
`offline_multilingual_passages_survive_reopening` (nqt-local) and
`offline_cli_query_uses_the_index_without_rescanning` (nqt-cli).

## Known gaps

- The gate threshold is not recorded inside bench report JSONs (the knob is
  env-scoped and the reports are files named `cal-<t>.json`); provenance
  lives in this document.
- Four unanswerable cases pass through the lexical-evidence path at every
  threshold; gate calibration cannot address them.
- Byte-weighted passage precision is structurally low (~1.5%): returned
  chunks carry full-paragraph context while judged spans are sentence-sized
  excerpts. Precision-first comparisons across pipeline variants (chunking,
  context expansion) will move this metric far more than the gate does.
- Cross-language en↔cs retrieval fails on this corpus at any threshold.
- WebAssembly runtime was not exercised here (M1 covers the portable-core
  build check); all measurements are the Linux x86-64 reference laptop.
