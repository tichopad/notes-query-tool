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
