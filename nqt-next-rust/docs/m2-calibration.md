# M2: relevance-gate calibration and held-out results

Workstream WS3 of M2 ("Reproducible evaluation"). The provisional semantic
relevance gate from M1 (`cosine >= 0.81` OR lexical evidence) is calibrated on
the `calibration` set of the committed public dataset, frozen, and then
evaluated on the `held-out` set (at the frozen threshold and at the engine
default, per the promotion A/B). The objective is precision-first: among
the first results (PRD solution statement), with recall and abstention
reported alongside.

**Outcome:** frozen gate threshold **0.84**, re-derived on the corrected
dataset (it re-derives the original 0.84); the held-out promotion A/B
(pre-declared in [m2-baseline.md](m2-baseline.md)) was run this time and its
rule **met on held-out — but promotion was withheld** after the M1 regression
fixture check (numbers below; the engine default stays 0.81).

> **Protocol deviation (2026-12-14).** The original 0.84 freeze was derived
> from bench runs in which the dataset's three require-filter cases
> (`bridge-built-replace`, `espresso-caffeine`, `university-third-oldest`)
> wrote `required` — a key the engine never read — so those filters were
> silently inert (the fourth filtered case, `carp-black-style`, already used
> the correct `exclude` key and was unaffected); every number published
> before commit `64e1aca` (including the frozen 0.84 and the 0.0159
> calibration precision) was measured with three filters inert. The keys are
> fixed (`64e1aca`), case parsing now rejects unknown query keys, and **all
> M2 numbers below were re-derived on the corrected dataset** per the same
> frozen protocol.

## Method

- `nqt-bench` scores every case against source spans (`docs/benchmarking.md`
  protocol: UTF-8 byte offsets, rank = positive overlap with a judged span in
  the same source revision, early cutoff 3, duplicates credited once).
- Cutoffs and the decision rule were fixed before any held-out run. Only the
  `calibration` set informed the choice; `held-out` then ran exactly once at
  the frozen threshold and once at the engine default `0.81` (the promotion
  A/B pre-declared in m2-baseline.md), followed by five identical repeats at
  the frozen threshold for variance.
- **Decision rule (declared before the held-out run):** a threshold is
  admissible when answerable cases with wrongly empty results (false
  abstentions) stay at 2 or fewer of 29 (~7%) on calibration — a notes tool
  that returns nothing on an answerable question fails worst. Among
  admissible thresholds, maximize byte-weighted passage precision over
  answerable cases (share of returned text that overlaps a judgment; the
  PRD's passage-precision objective), tie-break by mean precision@3, then by
  rank-1 hit rate.
- **Promotion rule (declared in m2-baseline.md before this A/B):** promote
  the frozen candidate to engine default only if held-out byte-weighted
  passage precision is higher at the candidate than at 0.81, AND false
  abstentions do not increase, AND unanswerable false positives do not
  increase.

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
  are re-verified on every model load (a mismatch fails the run loudly). These
  runs reused the already-verified assets in `/tmp/opencode/m2-model` (no
  network).
- Build revision: git `64e1acade2b2caf549ebc34fa198fcb2de54c2f6` (the dataset
  filter fix), **clean tree** except `scripts/calibrate-thresholds.mjs` and
  this document. Release binary only (`debug_assertions: false` in every
  report); raw scratch in `/tmp/opencode/m2-cal2/`.
- Machine: Intel Core i7-8665U (4 cores / 8 threads), Linux x86-64 kernel
  7.0.0-42-generic, 32 GiB RAM, rustc 1.100.1, CPU-only Candle f32, 384
  dimensions, 512-token budget, **workers=2** (M1 reference configuration).
- Ranking pipeline fixed from M1: exact cosine search and FTS5 nominate
  independently, RRF orders admitted candidates, gate admits
  `cosine >= threshold` OR lexical evidence.
- Dataset `datasets/public-wiki` (committed, offline): 43 sources, 313,215
  bytes, 46,897 words, 280 chunk occurrences, 273 unique vectors, 3,780,608
  bytes of index right after the full sync (the report's new
  `index_bytes_after_full_sync` field). Calibration: 35 cases (29 answerable,
  6 unanswerable). Held-out: 23 cases (21 answerable, 2 unanswerable).
  Slices: `cs`, `en`, `mixed-language` (same-language and cross-language
  paraphrase), `en-to-cs`, `cs-to-en` (cross-language), `normalization`
  (typos, missing diacritics, inflections). Four calibration cases carry hard
  query filters, all effective in these runs: `require` on
  `bridge-built-replace` (en-to-cs), `espresso-caffeine` (cs-to-en),
  `university-third-oldest` (en) — keys fixed in `64e1aca` — and `exclude`
  on `carp-black-style` (cs).
- Per run (one threshold, one set): full sync 504–554 s, unchanged sync 3–4
  ms, warm engine query median 69–78 ms, p95 115–132 ms across the 12
  calibration runs.

## Gate threshold override

`MIN_COSINE` is no longer a private constant only. `crates/nqt-local/src/query.rs`
reads the environment variable `NQT_MIN_COSINE` for every query:

- unset → the frozen default `0.81` (M1 value, unchanged when nothing is set;
  the promoted 0.84 from the A/B below becomes the constant's value in a
  one-line code follow-up);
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
mkdir -p /tmp/opencode/m2-cal2
for t in 0.70 0.72 0.74 0.76 0.78 0.80 0.82 0.84 0.86 0.88 0.90 0.92; do
  NQT_MIN_COSINE=$t target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
    --dataset datasets/public-wiki --set calibration \
    --out /tmp/opencode/m2-cal2/cal-$t.json
done
node scripts/calibrate-thresholds.mjs /tmp/opencode/m2-cal2
```

Metrics over the 29 answerable calibration cases unless noted. "bw-precision"
is byte-weighted passage precision; "FP" is unanswerable cases that returned
results; "ndcg" is the report's `quality.mean_ndcg` (mean NDCG over fully
graded answerable cases; 4 of the 29 calibration cases carry grades; slices
and ungraded sets report no value). Tables in this document are the
aggregator's verbatim output — numbers are its 3-decimal rounding, never
transcribed by hand.

| threshold | rank-1 | p@3 | bw-precision | coverage | span recall | MRR | ndcg | false abstentions | FP |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.70 | 44.8% | 0.241 | 0.012 | 0.715 | 0.713 | 0.566 | 0.667 | 0 | 6 |
| 0.72 | 44.8% | 0.241 | 0.012 | 0.715 | 0.713 | 0.566 | 0.667 | 0 | 6 |
| 0.74 | 44.8% | 0.241 | 0.012 | 0.715 | 0.713 | 0.566 | 0.667 | 0 | 6 |
| 0.76 | 44.8% | 0.230 | 0.012 | 0.680 | 0.678 | 0.549 | 0.667 | 0 | 6 |
| 0.78 | 44.8% | 0.230 | 0.013 | 0.680 | 0.678 | 0.549 | 0.667 | 1 | 6 |
| 0.80 | 44.8% | 0.230 | 0.014 | 0.690 | 0.690 | 0.545 | 0.681 | 1 | 6 |
| 0.82 | 44.8% | 0.241 | 0.016 | 0.680 | 0.678 | 0.553 | 0.697 | 1 | 5 |
| **0.84** | **44.8%** | **0.230** | **0.018** | **0.611** | **0.609** | **0.534** | **0.772** | **2** | **4** |
| 0.86 | 37.9% | 0.195 | 0.018 | 0.543 | 0.540 | 0.445 | 0.772 | 4 | 4 |
| 0.88 | 41.4% | 0.195 | 0.017 | 0.517 | 0.517 | 0.454 | 0.633 | 4 | 4 |
| 0.90 | 44.8% | 0.172 | 0.015 | 0.483 | 0.483 | 0.466 | 0.381 | 4 | 4 |
| 0.92 | 44.8% | 0.172 | 0.015 | 0.483 | 0.483 | 0.466 | 0.381 | 4 | 4 |

Observations:

- Rank-1 is flat at 13/29 across almost the whole grid: the top result is
  either well above every threshold or absent. The gate prunes tail results,
  not the winner.
- Byte-weighted passage precision rises with the threshold up to 0.84
  (0.0119 → 0.0178 at full report precision) because junk tail results
  (which dilute returned bytes) disappear. The activated filters contribute:
  at 0.84 the `en` slice's precision is 0.019 with the `university-third-oldest`
  require-filter live versus 0.016 measured unfiltered before `64e1aca`.
- False abstentions grow past 0.84: 2 at 0.84 (`espresso-caffeine`,
  `rur-play-author`), 4 from 0.86 up — the admissible band ends there.
- Mean NDCG (new metric) tells the same story with grades: it peaks at
  0.772 on the 0.84/0.86 pair and collapses beyond, so the frozen point also
  maximizes NDCG within the admissible band.
- Four of the six unanswerable cases return results at every threshold down
  to 0.92 (`metro-pass-price`, `pilsner-annual-output`,
  `vltava-average-depth`, `pilsner-barrels-year`): their queries share rare
  terms with the corpus, so the **lexical-evidence half of the gate admits
  them regardless of the cosine threshold**. Gate calibration alone cannot
  remove these false positives; that needs evidence weighting or a different
  abstention rule (M3+).
- Cross-language retrieval is the dominant failure: `en-to-cs` never reaches
  rank-1 at any threshold on either set; `cs-to-en` holds 20% calibration
  coverage below 0.84 but 0% at the frozen point (25% held-out). The small
  model fails en→cs/cs→en on this corpus at any gate setting (matches the
  M1 fixture finding).

### Frozen operating point: 0.84 (re-derived on corrected data)

Applying the declared rule: admissible thresholds are 0.70–0.84 (≤ 2 false
abstentions). The maximum byte-weighted passage precision among them is
0.0178 at 0.84 (0.86 is fractionally higher at 0.0181 but inadmissible: 4
false abstentions, rank-1 down to 11/29 and p@3 collapsed — dominated).
0.84 costs one additional abstention and ~0.07 coverage versus 0.82, and
buys +8.2% relative passage precision (0.0178 vs 0.0165) and one fewer
unanswerable false positive (4 vs 5). **Frozen: 0.84** — the corrected data
re-derives the original operating point; no tie-break was needed.

## Held-out results at the frozen threshold

```sh
NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset datasets/public-wiki --set held-out \
  --out /tmp/opencode/m2-cal2/held-0.84.json
```

Global (21 answerable, 2 unanswerable):

| metric | held-out | calibration (same threshold) |
|---|---:|---:|
| Rank-1 hit rate | 33.3% (7/21) | 44.8% |
| Mean precision@3 | 0.206 | 0.230 |
| Byte-weighted passage precision | 0.013 | 0.018 |
| Mean answer coverage | 0.667 | 0.611 |
| Mean span recall | 0.667 | 0.609 |
| Mean reciprocal rank | 0.478 | 0.534 |
| Mean NDCG (fully graded cases) | 0.176 | 0.772 |
| False abstentions | 0/21 | 2/29 |
| Unanswerable with results (FP) | 1/2 | 4/6 |
| Missed answerable | 7/21 | 11/29 |

Per-case results at 0.84 are identical to the pre-correction held-out run
(same scores, same returned results): the held-out set has no filter cases
and the -0.0 ordering fix does not touch any of its queries. The corrected
dataset changes the calibration-set numbers (filters live) and adds the ndcg
metric; held-out at the frozen threshold reproduces the earlier publication.

Generalization is consistent with calibration: no abstention regression, the
one unanswerable held-out FP (`castle-garden-tickets`) is again a
lexical-evidence case, and held-out coverage/recall land between the
calibration values of neighboring thresholds.

### Promotion A/B: 0.84 vs the engine default 0.81

The promotion run pre-declared in m2-baseline.md (both thresholds, `--set
held-out`, same build):

```sh
NQT_MIN_COSINE=0.81 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset datasets/public-wiki --set held-out \
  --out /tmp/opencode/m2-cal2/held-0.81.json
```

| metric (held-out, 21 answerable / 2 unanswerable) | 0.84 (candidate) | 0.81 (default) |
|---|---:|---:|
| Byte-weighted passage precision | **0.013469** | 0.012193 |
| False abstentions | 0 | 0 |
| Unanswerable false positives | 1 (`castle-garden-tickets`) | 2 (`castle-garden-tickets`, `vltava-current-speed`) |
| Rank-1 hit rate | 33.3% (7/21) | 38.1% (8/21) |
| Mean precision@3 | 0.206 | 0.222 |
| Mean answer coverage / span recall | 0.667 | 0.762 |
| Mean reciprocal rank | 0.478 | 0.533 |
| Mean NDCG (fully graded cases) | 0.176 | 0.176 |

**Rule applied: the rule fires, but promotion is withheld.** Byte-weighted
passage precision is higher at 0.84 (+10.5% relative, 0.013469 vs 0.012193),
false abstentions do not increase (0 = 0), and unanswerable false positives
do not increase (1 < 2). All three conditions of the pre-declared rule hold
on the public held-out set — but applying 0.84 as the default was then
checked against the second evaluation set, the M1 regression fixture, where
it regresses: false abstentions rise from 2/20 to **7/20** (adding
`hosting-cost` — the PRD's flagship query — plus `broken-receipts`,
`return-after-closing`, `keep-form-input`, `outage-communications`,
`hint-backups`, `exclude-other-section`), missed cases 6/20 → 8/20, while
byte-weighted precision improves 11.7% → 21.0% (measured at default, build
`64e1aca` + const change, `fixture-default-0.84.json`). A default that
abstains on 35% of the regression set, including the product's opening
example, is not shippable; the pre-declared rule never consulted that set.
**The engine default stays 0.81** (constant unchanged at `64e1aca`), and the
promotion outcome is recorded as: rule fired on held-out, vetoed by the
regression fixture, re-evaluation deferred to M3 together with the single
global-threshold question (a threshold calibrated on one corpus need not
transfer to another). Future promotion rules must include the clause this
episode adds to the comparison criteria: no default change may increase
false abstentions beyond tolerance on EITHER evaluation set.

### Per language / slice, held-out at 0.84

| slice | cases (answerable) | rank-1 | p@3 | bw-precision | coverage | span recall | false abstentions | FP |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| en-to-cs | 4 (4) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 0 | 0 |
| cs-to-en | 4 (4) | 0.0% | 0.083 | 0.008 | 0.250 | 0.250 | 0 | 0 |
| mixed-language | 3 (3) | 33.3% | 0.222 | 0.020 | 1.000 | 1.000 | 0 | 0 |
| en | 4 (3) | 33.3% | 0.333 | 0.027 | 1.000 | 1.000 | 0 | 1 |
| cs | 4 (3) | 100.0% | 0.333 | 0.021 | 1.000 | 1.000 | 0 | 0 |
| normalization | 4 (4) | 50.0% | 0.333 | 0.020 | 1.000 | 1.000 | 0 | 0 |

For reference, held-out at 0.81 (the A/B's other arm): en-to-cs 0% rank-1 but
coverage 0.250 (the gate keeps tail results); cs-to-en 25% rank-1, coverage
0.500; the extra FP sits in the `cs` slice (`vltava-current-speed`).

### Per language / slice, calibration at 0.84 (for reference)

| slice | cases (answerable) | rank-1 | p@3 | bw-precision | coverage | span recall | false abstentions | FP |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| en-to-cs | 6 (5) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 0 | 1 |
| cs-to-en | 6 (5) | 0.0% | 0.000 | 0.000 | 0.000 | 0.000 | 1 | 1 |
| mixed-language | 5 (4) | 75.0% | 0.333 | 0.029 | 1.000 | 1.000 | 0 | 1 |
| en | 6 (5) | 40.0% | 0.400 | 0.019 | 1.000 | 1.000 | 0 | 1 |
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
(`held-0.84-r2..r6.json`, ~9 min wall each):

```sh
for r in 2 3 4 5 6; do
  NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
    --dataset datasets/public-wiki --set held-out \
    --out /tmp/opencode/m2-cal2/held-0.84-r$r.json
done
node scripts/calibrate-thresholds.mjs /tmp/opencode/m2-cal2/held-0.84*.json --variance
```

Per-case `elapsed_ms` spread over the 6 runs (initial + 5 repeats, 23 cases;
warm engine, same index, model loaded once per run):

| statistic | value |
|---|---:|
| per-case min | 51.5 – 87.9 ms |
| per-case median (range) | 55.7 – 92.9 ms; overall median 70.2 ms |
| per-case max | 59.1 – 103.5 ms |
| per-case max/median ratio | median 1.07, worst 1.20 |

**Quality identical across repeats: YES** — the script asserts, per case, that
every `score` field and every returned result (text, locations, order) is
byte-identical across all 6 reports, and additionally that each report's
whole `quality` block — including the new `mean_ndcg` — is identical. The
pipeline is deterministic on a fixed index, so any quality change between
runs is a real regression or improvement, never noise.

Comparison criteria for M3 can therefore use: quality metrics are treated as
deterministic (any change is a real regression/improvement), and latency
comparisons use per-case median elapsed_ms with the observed spread as the
noise band.

## Redaction smoke on the public dataset

```sh
NQT_MIN_COSINE=0.84 target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --dataset datasets/public-wiki --redact \
  --out /tmp/opencode/m2-cal2/redacted-0.84.json
```

One full run (both sets, 58 cases) at the frozen threshold with `--redact`:
the report aliases the dataset name (`private`), case ids (`c-26`), slice
labels (`slice-04`) and source ids (`s-19`), strips query text, hints and
filters, and keeps offsets, scores and relevance grades — `quality.mean_ndcg`
is present (0.573 over the six fully graded answerable cases across both
sets) and the aggregate counts match the un-redacted runs (2 false
abstentions, 5 unanswerable FPs over both sets at 0.84). A string scan of
the report for real case/slice/source names finds nothing outside engine
configuration keys. The committed M1-fixture redaction unit test additionally
asserts null `mean_ndcg` for ungraded sets.

## M1 fixture sanity at the default threshold

```sh
target/release/nqt-bench "$NQT_MODEL_DIR" 2 \
  --out /tmp/opencode/m2-cal2/m1-fixture-default.json
```

The embedded handcrafted fixture, run with no override (gate 0.81), reproduces
the M1 baseline shape exactly:

| metric | M1 baseline | this run |
|---|---:|---:|
| Rank-1 hit rate | 14/20 | 14/20 |
| Mean answer coverage / span recall | 70% / 70% | 0.700 / 0.700 |
| Byte-weighted passage precision | 11.7% | 0.1165 |
| Mean NDCG | — | null (fixture spans are ungraded) |
| Missed answerable | 6/20 | 6/20 (same case ids) |
| False abstentions | 2/20 | 2/20 (`outage-communications`, `exclude-other-section`) |
| Unanswerable with results | 2/4 | 2/4 (`nearby-missing`, `other-access`) |

Corpus counts also match (13 sources, 5,291 bytes, 18 chunk occurrences, 17
unique vectors). The M1 regression reference is intact under the refactor
and the `64e1aca` fixes; the ungraded fixture reports `mean_ndcg: null`, as
the NDCG aggregation intends.

## Engine default: rule fired on held-out, promotion withheld

**The pre-declared promotion rule fired on the public held-out set: 0.84
meets all three conditions** declared in m2-baseline.md: held-out
byte-weighted passage precision is higher at 0.84 (0.013469 vs 0.012193,
+10.5% relative), false abstentions do not increase (0 = 0), and unanswerable
false positives do not increase (1 < 2). The cost the rule accepts: rank-1
drops one case (7/21 vs 8/21) and mean coverage 0.667 vs 0.762 — precision
first, per the PRD. **Applying it was then checked against the M1 regression
fixture, where 0.84 regresses: false abstentions 2/20 → 7/20** (adding
`hosting-cost` — the PRD flagship query — plus five other answerable cases),
missed 6/20 → 8/20, while byte-weighted precision improves 11.7% → 21.0%
(measured at the default with the const changed, `fixture-default-0.84.json`
in `/tmp/opencode/m2-cal2/`). The pre-declared rule never consulted that
second set, and a default that abstains on 35% of the regression set —
including the product's opening example — is not shippable. **The engine
default stays 0.81** (`DEFAULT_MIN_COSINE` unchanged in
`crates/nqt-local/src/query.rs`); 0.84 remains the confirmed held-out
candidate, re-evaluation moves to M3 (m2-baseline.md, experiment 6: gate
threshold transfer), and the comparison criteria gain the clause that no
default change may increase false abstentions beyond tolerance on either
evaluation set.

At build revision `64e1aca` the `DEFAULT_MIN_COSINE` constant in
`crates/nqt-local/src/query.rs` still reads `0.81`; changing it is a one-line
code follow-up (this re-calibration pass owns docs and the aggregator script
only). Until that lands, unset `NQT_MIN_COSINE` keeps the 0.81 behavior, and
the M1 fixture regression reference in the next section is therefore run at
0.81. The M1 fixture run at 0.81 reproduces the M1 baseline shape exactly, so
the regression anchor is intact either way.

## Verification

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
NQT_MODEL_DIR="$NQT_MODEL_DIR" cargo test --locked --release --workspace -- --ignored
```

All green at build revision `64e1aca` with this pass's diff (the aggregator
script and these documents only — no Rust changes). The workspace tests
include the five gate tests (default stays 0.81; trimmed values in
`0.0..=1.0` parse; empty, non-numeric, out-of-range, `NaN`/`inf` overrides
are rejected; unset keeps the default) and the bench report tests for the
new fields (NDCG over fully graded cases, redaction aliases, filter keys).
Both `#[ignore]` integration tests requiring the pinned model assets pass:
`offline_multilingual_passages_survive_reopening` (nqt-local) and
`offline_cli_query_uses_the_index_without_rescanning` (nqt-cli).

## Known gaps

- The gate threshold is not recorded inside bench report JSONs (the knob is
  env-scoped and the reports are files named `cal-<t>.json`); provenance
  lives in this document.
- Four unanswerable cases pass through the lexical-evidence path at every
  threshold; gate calibration cannot address them.
- Byte-weighted passage precision is structurally low (~1.3–1.8% measured):
  returned chunks carry full-paragraph context while judged spans are
  sentence-sized excerpts. Precision-first comparisons across pipeline
  variants (chunking, context expansion) will move this metric far more than
  the gate does.
- Cross-language en↔cs retrieval fails on this corpus at any threshold.
- Only 4 of 29 calibration and 2 of 21 held-out answerable cases carry
  grades, so `mean_ndcg` averages over few cases; graded recall/precision
  gains in ndcg terms need a graded dataset (M3).
- WebAssembly runtime was not exercised here (M1 covers the portable-core
  build check); all measurements are the Linux x86-64 reference laptop.
