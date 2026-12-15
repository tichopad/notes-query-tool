# M3 retrieval experiments

## WS4 — Frozen chunking comparison

**Hypothesis:** Smaller indexed passages or sentence excerpts may reduce
irrelevant context; overlap may recover evidence split at a boundary; heading
context may help retrieval or dilute the score. Compare each change with the
same reference; do not combine changes.

Use the [WS3 Candle FP32 reference](m3-inference.md#ws3-decision): pinned
multilingual-e5-small, 384 dimensions, two CPU workers, same release build
and exact Rust/FTS5 search. Freeze the cosine gate at **0.81**, existing
lexical admission, equal-weight RRF (offset 60), and each query's original
result limit and 50-candidate minimum per retriever. No threshold tuning.
Use the committed public-wiki calibration set (29 answerable, six
unanswerable) and validate the compatible reference index before reuse.

| Arm | Only change from reference |
|---|---|
| `reference` | 512 passage tokens including prefix, special tokens and headings; zero overlap; return indexed passages |
| `tokens-256` | 256 passage tokens; query truncation remains 512 |
| `tokens-128` | 128 passage tokens; query truncation remains 512 |
| `overlap` | Rewind at most 128 source bytes within a section to a word boundary in the latter half of the preceding chunk; keep the 512-token cap and require new source coverage |
| `no-headings` | Omit generated heading context, retaining Markdown section boundaries and exact heading text in the source |
| `sentences` | Same index and ranked parents; use the eligible Unicode sentence with the most distinct query/hint terms (earliest on ties). Keep whole-source matches intact. Fall back to the parent when there is no positive sentence evidence and the parent passes the literal filters. Apply literal filters to the final excerpt; retrieve unfiltered parents for this arm, with no backfill beyond the original result limit. Merge equal excerpts from the retrieved parents at their first rank, keeping all their locations. |

Use M2 UTF-8 byte scoring: any positive overlap in the same source revision
earns a rank hit; union answer coverage; credit duplicate passage text once;
missing ranks count against precision@3. Report answerable byte-weighted
passage precision, coverage, span recall, rank-1 hits, precision@3, graded
NDCG and abstention/false-positive counts, including both cross-language
directions and per-slice/per-case differences.

Screen 256 before 128. Shortlist arms that improve byte-weighted passage
precision with no calibration increase in false abstentions or false
positives, no loss in rank-1 hits, and at most five percentage points of
mean answer coverage loss. Freeze any shortlist before opening public
held-out results (21 answerable, two unanswerable) and run the separate M1
regression fixture. Require the same gates on held-out and no increased
fixture false abstentions for promotion. Retain the reference absent that
evidence. The rank-1 and coverage guards prevent a narrower excerpt from
passing on precision alone.

Measure screening builds serially. Report indexing wall and CPU time, RSS,
model work, chunk and vector counts, index bytes and warm query percentiles
with sample counts. Separate single public screening builds from repeated
resource comparisons; do not interpret a single build or reused index as an
indexing speedup. Run three fresh M1 fixture builds per arm for a bounded
resource comparison. Treat its indexing costs as fixture-specific.

### Reproduce WS4

From `nqt-next-rust/`, use the pinned assets from the
[M2 handoff](m2-baseline.md#reproduce-the-m2-reports). The screen needs a
compatible reference index, e.g. the WS0 index. To build one from scratch,
run `nqt-bench` on public calibration with `--min-cosine 0.81
--create-index /path/to/reference` before screening, and point
`WS4_REFERENCE_INDEX` at it.

```sh
node scripts/prepare-public-wiki.mjs --validate
cargo build --locked --release --workspace
export NQT_MODEL_DIR=/tmp/opencode/m2-model
export WS4_REFERENCE_INDEX=/tmp/opencode/m3-runs/reference/wiki-index
# Optional archived reference check before evaluating any variant:
export WS4_REFERENCE_REPORT=/tmp/opencode/m3-models/final/cal-candle-0.81.json
out=/tmp/opencode/m3-chunk
node scripts/run-chunk-experiment.mjs screen "$out"
node scripts/run-chunk-experiment.mjs confirm "$out"
node scripts/run-chunk-experiment.mjs resources "$out"
```

The driver saves the release binary's SHA-256, calibration reports and diffs,
the frozen shortlist, fixture reports and any held-out confirmation. A repeat
skips already-written reports. If a fresh build stops before writing its
report, move its partial `index-<arm>` directory aside before resuming with
the same release binary. The `.time` files record elapsed, user and system
seconds followed by peak KiB RSS. `*.diff.json` compares every case and slice
and traces judged hits through candidate generation and admission where
diagnostics are available.

### WS4 run log

- Linux x86-64, i7-8665U, four cores/eight threads, 32 GiB RAM. Release
  build at `24da7e8456ac15c0adb3f1373a147f1823c26480` plus WS4 changes with
  Rust 1.100.1, two CPU workers. The pinned assets are 487,724,985 bytes.
  Public dataset validation passed: 43 files, 313,215 bytes, 46,897 words
  (whitespace-delimited). Corpus text is held by the benchmark loader;
  peak process RSS includes the loader and model initialization.
- `/tmp/opencode/m3-chunk/reference-check.json` confirms identical
  calibration passages, scores and candidate ranks to WS3 at 0.81.
  Reference: 280 chunks, 273 unique vectors, 3,780,608 index bytes. Rank-1
  13/29; precision@3 0.2414; byte-weighted precision 1.542%; coverage and
  span recall 69.0%; graded NDCG 0.7139; false abstentions 1/29; false
  positives 5/6. The reference screen reused its index.
- The fresh 256-token calibration build began after the reference check.
  Rust verification overlapped this screening build; use the screen for
  quality and counts, and the serial fixture repeats for timing comparisons.
- None of the public calibration judgments straddles a reference chunk
  boundary. Checked `chunks` in the reference SQLite index against each
  judgment's source ID and byte span: no judgment overlaps multiple chunks
  without being fully contained by one. The portable chunker test therefore
  exercises a boundary-spanning answer directly. Any public-calibration
  gain from overlap would be a change in retrieval/context on this set.
- Rust workspace tests, Clippy and the three pinned Candle probes passed.
  The 256-token arm rejected reuse of the reference index. Root
  `pnpm run fix && pnpm run check` stopped in `fix` at the two existing
  `noAssignInExpressions` errors in `scripts/prepare-public-wiki.mjs`;
  both changed Node scripts pass targeted Biome checks.
- Screen, confirmation and resource repeats completed serially on
  2026-12-14 with the pinned binary. `finalists.json` froze
  `["tokens-256"]` before any held-out run. Raw artifacts:
  `/tmp/opencode/m3-chunk/`.

### WS4 results

Calibration screen (29 answerable, 6 unanswerable; deltas vs reference):

| Arm | Rank-1 | Byte-wtd precision | Coverage | NDCG | FP | Screen verdict |
|---|---|---|---|---|---|---|
| reference | 13/29 | 1.542% | 0.690 | 0.714 | 5/6 | — |
| `tokens-256` | **17/29 (+4)** | **2.633% (+71%)** | 0.724 (+3.4pp) | 0.606 (−0.108) | 5/6 | **shortlisted** |
| `tokens-128` | 16/29 (+3) | 5.026% (3.3×) | 0.690 (0) | 0.636 | **6/6 (+1)** | rejected: new false positive |
| `overlap` | 14/29 (+1) | 1.537% (−0.00005) | 0.690 (0) | 0.744 (+0.030) | 5/6 | rejected: precision not improved |
| `no-headings` | 13/29 (0) | 1.507% (−0.0003) | 0.680 (−0.9pp) | 0.697 | 5/6 | rejected: no gain |
| `sentences` | 9/29 (−4) | 4.927% | **0.527 (−16.2pp)** | 0.479 | 5/6 | rejected: coverage collapse |

Case-level notes:

- `tokens-256` calibration gains concentrated in same-language slices
  (en rank-1 2→4, cs 4→5, normalization 2→3); one previously missed case
  found (`prague-population`). Six cases moved to rank 1; one regression
  (`sun-core-fusion` 1→3).
- `tokens-128` returned 22 irrelevant bytes on the unanswerable
  `sumava-snow-january` — the only false-positive increase in WS4.
- `overlap` improved three cases (`vltava-length-mouth` 2→1,
  `vltava-length-typo` 3→2, `christmas-eve-fish` 6→5) with no regressions
  and the best NDCG, but byte-weighted precision stayed flat, missing the
  strictly-positive gate. No public calibration judgment straddles a
  reference chunk boundary, so this set cannot show overlap's intended
  benefit.
- `sentences` dropped three rank-1 cases entirely
  (`christmas-dinner-customs`, `coffee-java-americas`,
  `carp-black-style`); excerpt-level literal filtering removes the parent
  when the chosen sentence lacks the filtered term.

`tokens-256` confirmation:

- M1 fixture: **passed** (no new false abstentions).
- Public held-out (21 answerable, 2 unanswerable): **failed** — coverage
  0.762→0.667 (−9.5pp against the −5pp gate), missed answerable 5→7.
  `smetana-mavlast-deaf` (9→missed) and `smetana-moldau-movement`
  (2→missed) dropped out; losses concentrated in the cross-language
  slices (cs-to-en 0.50→0.25, en-to-cs 0.25→0.00). Byte-weighted
  precision still improved (+0.6pp) and rank-1 stayed flat (8→8).

Resources:

| Arm | Chunks | Vectors | Index bytes | Warm query median |
|---|---|---|---|---|
| reference | 280 | 273 | 3,780,608 | 68.5 ms (34 samples) |
| `tokens-256` | 507 (+81%) | 499 | 3,833,856 (+1.4%) | 82.0 ms |
| `tokens-128` | 1,057 (3.8×) | 1,044 | 4,042,752 (+7%) | 77.0 ms |
| `overlap` | 284 | 277 | 3,870,720 | 72.8 ms |
| `no-headings` | 279 | 272 | 3,751,936 | 71.3 ms |
| `sentences` | 280 (reused) | 273 | 3,780,608 (reused) | 74.1 ms |

Chunk/vector/index counts are exact. Screening build wall times were
contaminated by overlapping verification work and are quality-only per
protocol. Three serial fresh M1 fixture builds per arm showed no resource
difference at fixture scale (13 sources, 17–23 chunks): ~15 s wall,
~1,187 MiB peak RSS, ~12.5 s full sync, 71–77 ms warm median for every
arm. Index growth from smaller chunks is modest because the per-chunk
vector dominates and only chunk text multiplies.

### WS4 decision

**Retain the reference: 512-token passages, heading enrichment, no
overlap, whole-passage results.** No arm promoted.

- `tokens-256` won the calibration screen on precision and rank-1 but
  failed held-out confirmation: the coverage loss (−9.5pp) is over twice
  the gate, and the losses are cross-language cases whose embeddings
  appear to need the surrounding context a 512-token passage carries.
  Smaller chunks help same-language localization but hurt cross-language
  bridging — the precision gain did not generalize.
- `tokens-128` adds a false positive on top of the same trade-off.
- `overlap` is the cheapest arm (+4 chunks) and strictly improved ranks
  where it changed anything, but cannot demonstrate its purpose on a set
  with no boundary-straddling judgments; revisit only if such judgments
  enter the corpus.
- Heading enrichment earns its keep: removing it slightly worsened every
  metric.
- Sentence-level extraction is a coverage hazard as specified:
  excerpt-level literal filtering can empty a passing parent
  (`carp-black-style`). Any future excerpt arm must filter before
  selection or backfill.

## WS5 — Miss diagnosis (before any ranking change)

Source: the WS4 reference calibration traces
(`/tmp/opencode/m3-chunk/cal-reference.json`, 29 answerable + 6
unanswerable at gate 0.81, candidate diagnostics on). No new runs for
this section. Reference calibration: rank-1 13/29, missed answerable
9/29, false abstentions 1/29, false positives 5/6.

Every missed or sub-rank-1 case is attributed to exactly one of:
candidate generation (never entered either candidate list), admission
(failed the cosine gate and lexical evidence), ranking (admitted and
returned below rank 1), or passage selection/context.

### Missed answerable cases (9): all admission failures

All nine judged passages entered the semantic candidate pool (ranks
4–41 of 50) with similarity below the 0.81 gate, and none was
lexically admitted. **No case traces to candidate generation.**

| Case | Slice | Semantic rank | Similarity | Lexical before admission |
|---|---|---:|---:|---|
| bridge-built-replace | en-to-cs | 4 | 0.7814 | absent |
| university-faculties-location | en-to-cs | 14 | 0.7813 | absent |
| lager-water-plzen | en-to-cs | 16 | 0.8083 | absent |
| longest-czech-river | en-to-cs | 20 | 0.7961 | absent |
| prague-population | cs-to-en | 13 | 0.7943 | absent |
| bridge-construction-start | cs-to-en | 20 | 0.7955 | absent |
| beer-ingredients | cs-to-en | 35 | 0.7634 | absent |
| sumava-czech-peak | cs-to-en | 41 | 0.7443 | absent |
| rur-play-author | normalization | 8 | 0.7580 | rank 5, not admitted |

Eight are cross-language: the embedder scores the right passage just
under the gate and the query shares no terms with it, so neither
admission path fires (the WS3 model gap, not a fusion gap).
`rur-play-author` (the one false abstention) also reached the lexical
list at rank 5, but with a single non-rare matched term
(IDF-weighted evidence 4.22) the two-term/rare rule rejects it.

### Returned below rank 1 (7): ranking failures

| Case | Slice | Judged (sem, lex) | Rank-1 winner (sem, lex) | Returned |
|---|---|---|---|---:|
| bridge-statues-erected | en | 3, 1 | 1, 2 | 2 |
| coffee-yemen-sufis | en | 4, 1 | 1, 2 | 2 |
| coffee-java-americas | en | 3, 1 | 1, 2 | 2 |
| bridge-stone-laying | normalization | 4, 1 | 1, 3 | 2 |
| vltava-length-mouth | cs | 1, 4 | 4, 1 | 2 (lost equal-RRF tie) |
| vltava-length-typo | normalization | 2, 3 | 4, 1 | 3 |
| christmas-eve-fish | en-to-cs | 2, — | 4, 4 | 6 |

Two patterns: (a) in the en/normalization cases the judged passage is
lexical rank 1 but semantic rank 3–4, and equal-weight RRF keeps the
semantic-rank-1 winner — semantic weighting cannot fix these; (b)
`vltava-length-mouth` is an exact equal-RRF tie lost on the lexical
tie-break, and `christmas-eve-fish` is a semantic-rank-2 passage with
no lexical evidence buried behind four dual-list candidates — both are
fixable by semantic-first ordering.

### Passage selection / context

No missed case involves excessive context; the returned judged
passages are the indexed 512-token passages. Low byte-weighted
precision (1.542%) is the context problem WS4 already measured; WS5
does not re-open it.

### Candidate recall at reranking depths (WS6 input)

Judged-passage presence in the pre-gate / pre-admission pools, 29
answerable calibration cases:

| Depth | Semantic | Lexical | Either |
|---:|---|---|---|
| 5 | 21/29 | 19/29 | 22/29 |
| 10 | 22/29 | 20/29 | 22/29 |
| 20 | 27/29 | 20/29 | 27/29 |
| 50 | 29/29 | 20/29 | 29/29 |

The lexical pool plateaus at 20/29: the nine cross-language/rur misses
never enter it. The two judged passages beyond semantic depth 20 are
cs-to-en (`beer-ingredients` @35, `sumava-czech-peak` @41). A reranker
bounded at depth 20 can reach 27/29; depth 50 reaches all 29 — but
recall alone cannot promote below-gate passages without an admission
change. These are semantic-only and lexical-only diagnostics; product
behavior is unchanged, and a required inference failure remains a hard
error (`EngineError::Inference` propagates; no silent lexical
fallback).

### Unanswerable cases at 0.81 (5/6 false positives)

| Case | Top semantic similarity | Semantically admitted | Best lexical IDF sum | Lexically admitted |
|---|---:|---:|---:|---|
| metro-pass-price | 0.8526 | 3 | 6.38 | yes |
| vltava-average-depth | 0.8471 | 11 | 6.86 | yes |
| pilsner-annual-output | 0.8268 | 6 | 6.97 | yes |
| pilsner-barrels-year | 0.8392 | 2 | 12.20 | yes |
| bridge-visitors-year | 0.8308 | 6 | 5.61 (single terms) | no |
| sumava-snow-january | 0.8046 | 0 | 5.61 (single terms) | no |

Two FPs (`metro-pass-price`, `vltava-average-depth`) clear even the
0.84 candidate gate semantically — an embedding limit WS3 already
bounded; no admission or fusion rule in scope removes them. Three FPs
rely on lexical evidence with IDF sums 6.38–12.20 (`bridge-visitors-year`
and the correctly abstaining `sumava-snow-january` are already
lexically rejected: single non-rare terms). The lowest judged-passage
lexical IDF sums on answerable cases are 2.72–4.22
(`vltava-length-mouth`, `vltava-length-typo`, `beer-composition-water`,
`rur-play-author`), so no IDF threshold both admits those and rejects
the FPs — but every *returned* judged passage also cleared the
semantic gate, so a high IDF bar only prunes non-judged lexical
admissions. It cannot rescue `rur-play-author` (4.22 < every
separating threshold); its miss is a gate/model matter, not lexical
admission.

## WS5 — Frozen fusion and abstention comparison

**Hypothesis:** (1) semantic-emphasized fusion fixes the tie/ordering
losses (`vltava-length-mouth`, `christmas-eve-fish`) without breaking
the en-slice pattern (judged lexical-rank-1 passages keep their
winner's semantic rank ahead, so no change is expected there);
(2) IDF-weighted lexical admission prunes the lexical-evidence false
positives without touching answerable results; (3) the M2 threshold
rule re-derived per arm keeps false abstentions and false positives
balanced. Changing ranking cannot fix the eight cross-language
  admission misses; WS6 uses those traces to bound a rank-only change.

Reference: WS3 Candle FP32, pinned multilingual-e5-small, two workers,
exact Rust search, gate 0.81, 50-candidate minimum, per-query limits,
WS4-retained 512-token passages. **All arms are query-time changes
reusing the WS0/WS4 reference index** (`--reuse-index`; the index
configuration is unchanged). Freeze before running; one factor at a
time.

Fusion arms (reference lexical admission):

| Arm | Fusion score (one-based ranks, offset 60) |
|---|---|
| `rrf-equal` | Reference: `1/(60+sem) + 1/(60+lex)`; lexical rank then passage ID break ties |
| `rrf-semantic-2x` | `2/(60+sem) + 1/(60+lex)`; same tie-breaks |
| `semantic-first` | Semantic rank primary: `1 + 1/(60+sem)` when semantically admitted, else `1/(60+lex)`; lexical rank then passage ID break ties |

Admission arms (reference `rrf-equal` fusion), query-text terms only,
exactly the reference's term set and eligibility filters:

| Arm | Lexical admission rule |
|---|---|
| `evidence` | Reference: any match for single-term queries, else one rare term (identifier-shaped or ≥8 chars in exactly one passage) or ≥2 distinct matched terms |
| `idf-7` | Σ ln(N/doc) over distinct matched query terms ≥ 7.0 |
| `idf-10` | ≥ 10.0 |
| `idf-13` | ≥ 13.0 |

N is the indexed passage count (273) and `doc` the term's passage
count from `lexical_vocabulary`; unmatched terms contribute 0. The
grid brackets the measured FP sums (6.38–12.20); `idf-13` rejects all
four lexical FP admissions and approximates disabling lexical
admission.

Screen on public calibration at gate 0.81 with diagnostics. The
`rrf-equal`/`evidence` arm must reproduce
`/tmp/opencode/m3-chunk/cal-reference.json` exactly
(`--require-identical`) before any variant is interpreted. Shortlist
arms with, versus reference: no false-abstention increase, no
false-positive increase, no rank-1 loss, mean coverage loss ≤ 5pp, and
an improvement in at least one of rank-1 hits, precision@3,
byte-weighted precision, or false-positive count.

Threshold transfer: every shortlisted arm also runs the M2 12-point
sweep (0.70–0.92 step 0.02) on calibration in the same invocation
(`--sweep-cosine`; the sweep inherits the arm's fusion and admission).
Apply the M2 rule: admissible gates keep false abstentions ≤ 2/29;
among them maximize byte-weighted precision, tie-break precision@3
then rank-1. **Freeze each finalist as (arm, gate) in
`finalists.json` before opening held-out results.**

Confirmation per frozen finalist: one held-out run and one M1 fixture
run at the frozen gate and arm. Promote a rule only if, versus the
0.81 reference: held-out false abstentions and false positives do not
increase, fixture false abstentions do not increase, and at least one
of rank-1, precision@3 or byte-weighted precision improves on
held-out. Retain the reference otherwise. Fusion and admission
families screen independently; any combination is WS7's concern, not
WS5's.

Runs are query-only on the reused index; run serially and report warm
query medians with sample counts. Raw artifacts land in
`/tmp/opencode/m3-fusion/` with the release binary's SHA-256 pinned.

### Reproduce WS5

From `nqt-next-rust/` with the pinned assets and a built workspace:

```sh
node scripts/prepare-public-wiki.mjs --validate
cargo build --locked --release --workspace
export NQT_MODEL_DIR=/tmp/opencode/m2-model
# Optional overrides; defaults match the WS0/WS4 artifacts:
export WS5_REFERENCE_INDEX=/tmp/opencode/m3-runs/reference/wiki-index
export WS5_REFERENCE_REPORT=/tmp/opencode/m3-chunk/cal-reference.json
export WS5_HELD_REFERENCE=/tmp/opencode/m3-chunk/held-reference.json
export WS5_FIXTURE_REFERENCE=/tmp/opencode/m3-chunk/fixture-reference-r1.json
out=/tmp/opencode/m3-fusion
node scripts/run-fusion-experiment.mjs screen "$out"
node scripts/run-fusion-experiment.mjs confirm "$out"
```

The driver saves the binary digest, calibration reports with candidate
traces and sweeps, diffs against the WS4 reference, the frozen
finalists, and confirmation reports and decisions. A repeat skips
already-written reports.

### WS5 run log

- Linux x86-64, i7-8665U, 32 GiB RAM, release build at `5791b34` plus
  the WS5 implementation, Rust 1.100.1, two CPU workers, pinned assets
  (487,724,985 bytes). Screen ran 2026-12-14, confirmation 2026-12-15,
  serially. Binary SHA-256 pinned at `/tmp/opencode/m3-fusion/bench.sha256`
  (`fc038961…8872`). Raw artifacts: `/tmp/opencode/m3-fusion/`.
- `reference-check.json`: the `rrf-equal`/`evidence` arm at 0.81
  reproduces `/tmp/opencode/m3-chunk/cal-reference.json` exactly
  (identical results, scores and candidate lists), so the refactor
  preserves reference behavior and the WS4 traces remain the baseline.
- All 12 screen runs reused the WS0/WS4 reference index; query-only
  runs took ~10 s wall (~41 s with the 12-gate sweep), warm query
  medians 67–76 ms (34 samples), peak RSS ~1,188 MiB across arms —
  no resource signal, as expected for query-time rule changes.
- Rust fmt, Clippy (`-D warnings`) and workspace tests pass, including
  new unit tests for the fusion arms and IDF admission and a
  controlled-embedder integration test
  (`ws5_fusion_and_admission_arms_reorder_and_filter_deterministically`).
  The pinned-model release tests pass. Root `pnpm run fix && pnpm run
  check` still stops at the two pre-existing `noAssignInExpressions`
  errors in `scripts/prepare-public-wiki.mjs`; the new driver script
  passes targeted Biome checks.

### WS5 results

Calibration screen (29 answerable, 6 unanswerable; gate 0.81; deltas
vs reference):

| Arm | Rank-1 | p@3 | Byte-wtd precision | Coverage | NDCG | FA | FP | Screen verdict |
|---|---|---|---|---|---|---|---|---|
| reference | 13/29 | 0.241 | 1.542% | 0.690 | 0.714 | 1 | 5 | — |
| `rrf-semantic-2x` | 12/29 (−1) | 0.241 (0) | 1.557% | 0.690 | 0.795 (+0.081) | 1 | 5 | rejected: rank-1 loss |
| `semantic-first` | 12/29 (−1) | 0.230 (−0.011) | 1.567% | 0.690 | 0.795 (+0.081) | 1 | 5 | rejected: rank-1 and p@3 loss |
| `idf-7` | 13/29 (0) | 0.241 | 1.668% | 0.690 | 0.714 | 1 | 5 | shortlisted |
| `idf-10` | 13/29 (0) | 0.241 | 1.852% | 0.690 | 0.714 | 1 | 5 | shortlisted |
| `idf-13` | 13/29 (0) | 0.241 | 1.867% | 0.690 | 0.714 | 1 | 5 | shortlisted |

Fusion case moves (both arms): fixed `vltava-length-mouth` (2→1, the
predicted tie) and `vltava-length-typo` (3→2), improved
`christmas-eve-fish` (6→4 / 6→2) — but regressed
`christmas-dinner-customs` (1→2) and `oldest-university-north` (1→2).
Those are mixed-language cases whose judged passage is semantic rank 2
with lexical rank 1: equal-weight RRF promotes it above the semantic
rank-1 winner, and any semantic emphasis demotes it — the mirror image
of the en-slice pattern (judged lexical-rank-1, semantic 3–4, never
recovered). Fusion weighting is zero-sum on this set: net rank-1 −1,
so the frozen no-rank-1-loss gate rejects both arms despite the
+0.081 NDCG gain.

IDF admission prunes non-judged lexical admissions (case diffs show
only `returned_bytes` shrinking and one 6→5 improvement on
`christmas-eve-fish`); no answerable judged passage depends on
lexical-only admission, so every guard metric is flat. It cannot
change false-positive *counts* at 0.81 because all five FP cases also
clear the cosine gate semantically.

Threshold transfer (M2 rule applied to each arm's 12-point sweep):

| Arm | Frozen gate | FA | FP | Byte-wtd precision | Rank-1 | Note |
|---|---:|---:|---:|---:|---:|---|
| reference | 0.84 | 2 | 4 | 0.0178 | 13 | reproduces the M2 pick |
| `rrf-semantic-2x` | 0.84 | — | — | — | — | not shortlisted; sweep only |
| `semantic-first` | 0.84 | — | — | — | — | not shortlisted; sweep only |
| `idf-7` | 0.84 | 2 | 3 | 0.0240 | 13 | dominates reference 0.84 (FP 4→3, precision +35%) |
| `idf-10` | 0.82 | 1 | 5 | 0.0225 | 13 | 0.84 inadmissible (FA 3) |
| `idf-13` | 0.82 | 1 | 5 | 0.0235 | 13 | 0.84 inadmissible (FA 4) |

IDF admission removes the lexical-path false positives at high gates
(at 0.86: reference FP 4/6, `idf-7` FP 1/6), but creates its own false
abstentions there (`idf-13`: FA 16/29 at 0.90) — answerable cases
whose only admission was weak lexical evidence. The two semantic-path
FPs (`metro-pass-price`, `vltava-average-depth`) persist at every gate
on every arm, as diagnosed.

Confirmation of the frozen finalists (`finalists.json`, frozen before
the first held-out run):

| Finalist | Held-out vs 0.81 reference | M1 fixture vs 0.81 reference | Verdict |
|---|---|---|---|
| `idf-7` @ 0.84 | precision 0.0122→0.0173, FP 2→1, FA 0→0, rank-1 8→8; coverage 0.762→0.619 (−14.3pp), missed 5→8 | FA 2→**10**, missed 6→10, rank-1 14→10 | **fixture veto** |
| `idf-10` @ 0.82 | precision 0.0122→0.0158, FP 2→1, FA 0→0, rank-1 8→8; coverage −14.3pp, missed 5→8 | FA 2→**5**, missed 6→7 | **fixture veto** |
| `idf-13` @ 0.82 | precision 0.0122→0.0158, FP 2→1, FA 0→0, rank-1 8→8; coverage −14.3pp, missed 5→8 | FA 2→**5**, missed 6→7 | **fixture veto** |

### WS5 decision

**Retain the reference: equal-weight RRF, lexical-evidence admission,
gate 0.81.** No arm promoted.

- **Fusion:** semantic-emphasized variants trade mixed-language rank-1
  losses for cs/normalization tie wins — zero-sum on calibration, net
  rank-1 −1, rejected at the screen. Equal-weight RRF stays.
- **Admission:** IDF weighting delivers its hypothesized precision
  gain by pruning non-judged lexical admissions, with every guard
  metric flat on calibration. But the M2 gate-picking rule moved each
  arm to 0.82/0.84, and those gates repeat the M2 transfer failure on
  the M1 fixture (false abstentions 2→5/10). The held-out precision
  and FP gains (real, and rule-passing in isolation) cannot override
  the fixture veto per the frozen promotion rule.
- **Threshold transfer:** revisited per the M2 protocol on four
  independent arms. Every arm's calibration-optimal gate lands at
  0.82–0.84, and every such gate increases fixture false abstentions.
  The M2 objective (max precision subject to ≤2/29 false abstentions
  on one corpus) does not transfer across corpora; per-corpus or
  score-distribution-aware admission remains the open problem.
  `metro-pass-price` and `vltava-average-depth` are semantic-path FPs
  at any usable gate — an embedding limit, not an admission-rule one.
- **Not promoted, recorded for WS6+:** at the unchanged 0.81 gate the
  screen shows `idf-10`/`idf-13` improve calibration byte-weighted
  precision ~20% with flat guards, but that (arm, gate) combination
  was not a frozen finalist under the M2 gate rule, so it was never
  confirmed. A future phase may freeze IDF admission at 0.81 and
  confirm it; the calibration screen data is public and reusable.
- **WS6 input:** candidate recall is 27/29 at semantic depth 20 and
  29/29 at 50, but the nine missed cases are admission-gated, not
  rank-gated — a reranker over admitted candidates cannot recover
  them; a reranker over the pre-gate pool would need an admission
  change to return them. The seven returned-below-rank-1 cases sit at
  depths 2–6 and are rerankable; the diagnosis shows equal-weight RRF
  is not the binding constraint for four of them (en slice:
  lexical-rank-1 judged passages lose to semantic-rank-1 winners on
  genuine semantic gap, not fusion weight).

## WS6 — Frozen reranking feasibility screen

**Hypothesis:** A rank-only reranker can improve early results when the
answer is already admitted, but the useful headroom may be concentrated
outside the Czech ↔ English gap that motivated this experiment.

Use the archived WS5 public-wiki calibration reference only (29 answerable,
six unanswerable): pinned Candle multilingual-e5-small FP32, two CPU
workers, exact Rust search and FTS5, cosine gate 0.81, reference lexical
admission, equal-weight RRF, and unchanged passages, filters and query
limits. Candidate generation retains the 50-candidate minimum per retriever.
Count rank hits using any positive UTF-8 byte overlap in the same source
revision, through any attributed location. Credit duplicate text once;
missing ranks count against precision@3.

Compare reference rank-1 with an oracle that can promote any judged hit
in the first six admitted RRF results, the shortest prefix covering the
WS5 ordering misses. Also count judged hits anywhere in the admitted
union as a ceiling for *any* reranking depth. Pre-gate recall at depths
20 and 50 is diagnostic only. A reranker may permute the eligible prefix;
it may neither change admission nor rewrite an excerpt.

**Go/no-go:** Budget a second local model for this phase only if the
oracle can add at least one rank-1 hit in each cross-language direction.
This is a feasibility criterion for targeting the M2 multilingual gap,
not a claim that same-language gains have no value. If it passes, freeze a
pinned model, a conditional trigger and cost limits before running the
reference, unconditional and conditional arms at depth six. Confirm any
calibration finalist on public held-out and the M1 fixture under the
[M3 promotion rules](m3-plan.md#decision-rules). If it fails, defer before
model provisioning and leave held-out and fixture data unopened for WS6.

### WS6 results and decision

| Calibration slice | Reference rank-1 | Oracle, first six returned | Ceiling, all admitted |
|---|---:|---:|---:|
| English → Czech | 0/5 | 1/5 | 1/5 |
| Czech → English | 1/5 | 1/5 | 1/5 |
| Mixed-language | 4/4 | 4/4 | 4/4 |
| English | 2/5 | 5/5 | 5/5 |
| Czech | 4/5 | 5/5 | 5/5 |
| Normalization | 2/5 | 4/5 | 4/5 |
| **All answerable** | **13/29** | **20/29** | **20/29** |

Depth three already reaches 19/29. The only additional case at depth
six is `christmas-eve-fish` (English → Czech, rank 6). No additional
judged answers appear anywhere in the admitted union. Before admission,
either retriever finds a judged passage for 27/29 at depth 20 and 29/29
at 50. The gate excludes all nine missed answers, including eight of ten
cross-language cases.

The largest possible rank-1 gain is **7/29 (+24.1 percentage points)**,
assuming all existing rank-1 hits survive. Six gains are in the English,
Czech and normalization slices. An oracle that only permutes the first
six results lifts calibration precision@3 from 21/87 to 23/87
(0.241 → 0.264). This permutation leaves the returned bytes and
coverage unchanged: byte-weighted passage precision stays at 1.542%,
with one false abstention and five false positives.

**Defer neural reranking and retain equal-weight RRF at 0.81.** The
best-case improvement is one cross-language rank-1 hit in total and
zero in Czech → English. That fails the feasibility screen. No model was
provisioned, so incremental latency, peak RSS and neural ranking quality
are unmeasured. No held-out or fixture reranking comparison was run.
Reopen if an independently validated admission change creates rank-1
headroom within the bounded prefix in both directions, or if a new
judged workload establishes that same-language ordering alone warrants
measuring the added inference cost.

The archived WS4 and WS5 reports matched on results, scores and candidate
traces. Root `pnpm run fix && pnpm run check` stopped in `fix` on the two
existing `noAssignInExpressions` errors in `scripts/prepare-public-wiki.mjs`.

#### Reproduce the WS6 screen

Use the [WS5 run](#reproduce-ws5) reference JSON (or the identical WS4
reference). No new inference is needed. From `nqt-next-rust/`:

```sh
node scripts/compare-reports.mjs \
  /tmp/opencode/m3-chunk/cal-reference.json \
  /tmp/opencode/m3-fusion/cal-reference.json --require-identical \
  > /tmp/opencode/m3-ws6-reference-check.json
```

In the WS5 reference JSON, group cases with nonempty `judgments` by `slice`.
Count `score.first_relevant_rank` equal to 1 for the reference and in
1–6 for the bounded oracle. In the comparison JSON's `by_case`, count
either non-null `semantic_admitted` or `lexical_admitted` under
`first_judged_ranks.variant` for the full ceiling. For pre-gate recall,
count either `semantic_before_gate` or `lexical_before_admission` at or
below 20 or 50. For the precision@3
numerator, sum the number of positive
`score.relevant_returned_bytes_by_rank` entries in each case's first six,
capped at three per case; divide by three times 29.
