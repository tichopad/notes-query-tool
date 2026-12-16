# M3 handoff — streaming Candle

**Adopt `candle-streaming` for the CLI, local embedder and benchmark.**
The [frozen comparison](m3-measurements.md#ws7--frozen-comparison)
passed. Median full-index peak RSS fell from 1,189 to 825 MiB at 1k
files, below the provisional 1 GB target. Full indexing still takes
about 32 minutes, cold queries about seven seconds. No rebuild or asset
change is required. Select `--runtime candle` for the M2 buffered loader.
See [timings, variability and reproduction](m3-measurements.md#ws7-results).

## Final quality at 0.81

Three runs per loader and set matched archived M2 results and scores
and WS0 candidate diagnostics, including ordering, text and locations.
The default after promotion also matched buffered held-out results
(`default.json`, `default.diff.json` in the WS7 directory). The only
change is how weights are read; there is no interaction between multiple
promotions. Reusing the public index checks query compatibility; fresh
fixture builds exercise indexing too.

| Set / slice | Rank 1 | P@3 | Byte precision | Coverage = span recall | False abstentions | False positives |
|---|---:|---:|---:|---:|---:|---:|
| Public held-out | 8/21 | .222 | 1.219% | .762 | 0/21 | 2/2 |
| Czech | 3/3 | .333 | 1.922% | 1 | 0 | 1/1 |
| English | 1/3 | .333 | 1.714% | 1 | 0 | 1/1 |
| Czech → English | 1/4 | .167 | 1.205% | .500 | 0 | — |
| English → Czech | 0/4 | 0 | .305% | .250 | 0 | — |
| Mixed | 1/3 | .333 | 1.814% | 1 | 0 | — |
| Normalization | 2/4 | .250 | 1.194% | 1 | 0 | — |
| M1 fixture | 14/20 | .233 | 11.652% | .700 | 2/20 | 2/4 |
| Czech | 1/1 | .333 | 12.869% | 1 | 0 | — |
| English | 1/1 | .333 | 12.550% | 1 | 0 | — |
| Czech → English | 0/2 | 0 | 0 | 0 | 0 | — |
| English → Czech | 2/2 | .333 | 14.546% | 1 | 0 | — |
| Mixed | 1/2 | .167 | 9.901% | .500 | 1 | — |

Public: 43 files, 313,215 bytes, 280 chunks, 273 vectors. NDCG .176
on two graded cases. All five misses were cross-language. Both
`castle-garden-tickets` and `vltava-current-speed` returned results.
Fixture: 13 sources, 5,291 bytes, 18 chunks, 17 vectors, no graded
cases. Six misses include abstentions on `outage-communications` and
`exclude-other-section`. False positives: `nearby-missing`, `other-access`.
Fixture language rows are a subset; see `fixture-*.ws0.diff.json` for
filters, hints, duplicates, identifiers, normalization and multiple spans.

## Decisions

- [Exact Rust](m3-vector-search.md#evidence-and-decision): sqlite-vec
  sped up queries but exceeded sync and rebuild limits.
- [CPU Candle](m3-inference.md#recommendation), two workers, pinned
  [multilingual-e5-small FP32](m3-inference.md#ws3-decision), 384
  dimensions. ONNX CPU used more memory; GPU remains opt-in. Quantization
  lost precision and larger models did not resolve cross-language ranking.
- [512 tokens, headings, no overlap, whole passages](m3-retrieval.md#ws4-results):
  shorter chunks lost held-out coverage, extraction lost answers.
- [Equal RRF, lexical evidence or cosine ≥0.81](m3-retrieval.md#ws5--miss-diagnosis-before-any-ranking-change):
  weighting exchanged hits, stricter admission hurt fixture abstention.
  At 0.84 the [M2 fixture veto](m2-baseline.md#thresholds) still applies.
  [Defer reranking](m3-retrieval.md#ws6-results-and-decision): no
  recoverable Czech → English rank-1 gain after admission.

No ADR needed: the loader fits the existing inference boundary, digest
contract and index format.

## Verification

Linux x86-64, default features, after changing the default:

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
NQT_MODEL_DIR=/tmp/opencode/m2-model cargo test --locked --release --workspace -- --ignored
cargo build --locked -p nqt-core --target wasm32-unknown-unknown
```

All passed (105 workspace tests plus four pinned release tests;
`/tmp/flocked-michael/ws7-rust/output.log`). Coverage includes edits,
moves, deletion, exclusions, reuse and heading invalidation, incomplete
discovery, abrupt exit and resume, compatibility rejection and atomic
rebuild including failed publication. Offline CLI and retained-engine
tests cover reopening, no rescanning, identical buffered/streamed vectors,
multilingual attribution, UTF-8 byte ranges, literal filters, hints,
duplicate locations and inference errors distinct from abstention.
Flipping the final byte of a disposable weights copy and querying the
buffered 1k index offline with the default returned exit 1, SHA-256
failure and no results.

The public validator passed. Root `pnpm run fix && pnpm run check`
passed including 60 tests after splitting two validator assignments.
Unrelated automatic formatting of existing datasets and scripts was
reverted; a clean checkout still needs the format step before `check`.

WebAssembly was compile-only. macOS, Windows, 8 GB hosts, real private
corpora, first download and optional native backends were not exercised
in WS7. Real-model scaling beyond 1k remains unmeasured.

**Next starting point:** scope new bilingual judgments and independent
admission checks before another ranking experiment. The public set has
only four cases per direction and two negatives. Use the
[WS5 misses](m3-retrieval.md#ws5--miss-diagnosis-before-any-ranking-change)
to distinguish evidence rejected before ranking from poor ordering.
