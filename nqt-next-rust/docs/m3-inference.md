# M3 — Inference runtimes and models

## Frozen comparison

Compare buffered Candle CPU with ONNX Runtime CPU, both FP32, using the
same multilingual-e5-small encoder, input preparation, pooling, batch cap
of four, and two CPU workers. Separately compare buffered and streaming
Candle with identical computations. Keep exact Rust search, the 0.81
cosine gate, FTS5 lexical admission and default RRF, and the same per-case
query limits and `max(query.limit, 50)` candidate rule. Use UTF-8 bytes,
positive span overlap in the same source revision, cutoff three, and union
overlaps without duplicate rank credit.

Check short Czech, English and mixed-language inputs, mixed-length passage
batches and a query truncated to 512 tokens. Require the same 384 dimensions,
unit norm within `1e-5`, cosine at least `0.99999` and maximum absolute
component delta `1e-4` before timing. Then screen on public-wiki calibration,
confirm on held-out, and check the M1 fixture separately. Explain all rank or
admission changes; expect small floating-point score differences.

Measure three fresh builds per CPU runtime on the M1 fixture, six paired
cold CLI queries and retained-engine warm queries. Build the public ONNX
index once and reevaluate the compatible WS0 Candle index with the current
binary. The public indexing sample is supplemental; repeated Candle builds
at that size take around nine minutes each. Use the same release build
and filesystem for paired timings, alternating arm order. Report CPU time, RSS, assets, index size,
initializations and throughput. Keep first download outside timed runs. Test
GPU selection independently after the CPU comparison. Consider CPU runtime
promotion only with no judged precision/abstention regressions, at least 15%
improvement in median warm embedding or full sync, and no greater than 10%
regression in cold latency or RSS. Default distribution must keep offline
operation and CPU support on all three desktop targets.

## Setup

Run from `nqt-next-rust/`. Build `--features onnx` for CPU only, or
`--features onnx-gpu` to include WebGPU. The standard build needs neither.

```sh
cargo build --locked --release -p nqt-cli -p nqt-bench --features onnx
export NQT_MODEL_DIR=/tmp/opencode/m2-model   # see M2 handoff
export NQT_ONNX_MODEL_DIR=/tmp/opencode/m3-inference/assets
mkdir -p "$NQT_ONNX_MODEL_DIR/onnx"
revision=614241f622f53c4eeff9890bdc4f31cfecc418b3
for asset in tokenizer.json onnx/model.onnx; do
  curl -fL "https://huggingface.co/intfloat/multilingual-e5-small/resolve/$revision/$asset" \
    -o "$NQT_ONNX_MODEL_DIR/$asset"
done
sha256sum "$NQT_ONNX_MODEL_DIR"/{tokenizer.json,onnx/model.onnx}
```

For `onnx-gpu` on Linux x86-64, build with that feature instead and make
the matching `libwebgpu_dawn.so` from the ORT build's `ort.pyke.io` cache
available to the dynamic loader (`LD_LIBRARY_PATH`). The native build can be
provisioned from a verified build cache. CLI model files can be acquired on
first use or supplied via `--model-dir ... --offline`; neither runtime
requires network access after provisioning.

```sh
cargo build --locked --release -p nqt-cli --features onnx-gpu
# Linux x86-64, default ort-sys cache:
dawn="${XDG_CACHE_HOME:-$HOME/.cache}/ort.pyke.io/dfbin/x86_64-unknown-linux-gnu/28903773a7a8fcde725f3f599d406692e947a0c1356e3d39d6dae41d6452f959"
export LD_LIBRARY_PATH="$dawn${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
```

```sh
target/release/nqt index --root ~/notes --index-dir /path/to/onnx-index \
  --runtime onnx-cpu --model-dir "$NQT_ONNX_MODEL_DIR" --offline
target/release/nqt query --root ~/notes --index-dir /path/to/onnx-index \
  --runtime onnx-cpu --model-dir "$NQT_ONNX_MODEL_DIR" --offline --timings "query"
```

Use the same switches with `onnx-auto` on the GPU build. On Linux it skips
WebGPU if Vulkan only enumerates software adapters, or no adapters. GPU
session or execution failure falls back to CPU for the rest of the session.
A CPU inference error still fails the operation. Candle
and ONNX indexes are separate; switching runtime families requires a separate
index or explicit rebuild. Candle's streaming loader uses the existing Candle
index configuration. Unchanged synchronization does not initialize either
runtime.

## Asset and input equivalence

Both use `intfloat/multilingual-e5-small` revision
`614241f622f53c4eeff9890bdc4f31cfecc418b3`. Hugging Face's revision and linked
ETag matched the locally hashed single-file export:

| Asset | Bytes | SHA-256 |
|---|---:|---|
| `onnx/model.onnx` | 470,268,510 | `ca456c06b3a9505ddfd9131408916dd79290368331e7d76bb621f1cba6bc8665` |
| `model.safetensors` | 470,641,600 | `1a55775f53449dac10a2bcbc312469fac40b96d53198c407081a831f81c98477` |
| `tokenizer.json` | 17,082,730 | `0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39` |

Audited ONNX `GraphProto.initializer` against the safetensors header and
payload. There were 126 identical named initializers, including the 0–511
absolute position IDs. The other 72 match the safetensors matrices exactly
after transposing them for ONNX `MatMul`; the consuming nodes match the
corresponding encoder layer and projection names. The export omits the two
pooler tensors that neither path uses. It returns `last_hidden_state`.

The Rust paths share the pinned tokenizer, `query: ` and `passage: `
prefixes, special tokens, 512-token query truncation, passage budget,
right padding and attention mask. The same token IDs, segment IDs and
mask enter each runtime (lossless integer widening to i64 for ONNX).
Both use the same Rust masked mean and L2 normalization. Seven probes
covered Czech, English, mixed input, a padded passage batch and a
truncated query. All ONNX vectors had 384 dimensions and passed the
normalization check; cosine printed as 1.0000000000 in all seven,
and component deltas ranged from `6.33e-8` to `1.19e-7`. Streaming Candle
was bit-identical. The streaming loader authenticates the bytes as it
reads them directly into CPU tensor buffers, and publishes no model until
the complete SHA-256 check passes.

## Retrieval quality

At 0.81, Candle and ONNX CPU returned identical ordered passages,
locations, RRF scores and judgment scores on all 82 cases. Pre-gate
neighbor order, semantic admission and lexical ranks also matched.
The maximum shared-neighbor cosine drift was `1.69e-7`, consistent with
f32 kernels rounding differently; it changed no retrieval decision.
The fixture comparison of the two Candle loaders matched even the
diagnostic cosine values.

| Set | Rank-1 | P@3 | Byte-weighted precision | Coverage / span recall | NDCG | Missed | False abstentions | False positives |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Public calibration | 13/29 | 0.241 | 0.01542 | 0.690 / 0.690 | 0.714 | 9/29 | 1/29 | 5/6 |
| Public held-out | 8/21 | 0.222 | 0.01219 | 0.762 / 0.762 | 0.176 | 5/21 | 0/21 | 2/2 |
| M1 fixture | 14/20 | 0.233 | 0.11652 | 0.700 / 0.700 | — | 6/20 | 2/20 | 2/4 |

| Public slice | Calibration rank-1 / coverage | Held-out rank-1 / coverage |
|---|---:|---:|
| Czech | 4/5 / 1.00 | 3/3 / 1.00 |
| English | 2/5 / 1.00 | 1/3 / 1.00 |
| Czech → English | 1/5 / 0.20 | 1/4 / 0.50 |
| English → Czech | 0/5 / 0.20 | 0/4 / 0.25 |
| Mixed-language | 4/4 / 1.00 | 1/3 / 1.00 |
| Normalization | 2/5 / 0.80 | 2/4 / 1.00 |

Full slice metrics and case-by-case differences are in `wiki-cal.diff.json`,
`wiki-held.diff.json`, `fixture-onnx.diff.json` and `fixture-streaming.diff.json`.

## Reproduce the comparison

The measured Linux x86-64 build used Rust 1.100.1, the release profile,
`onnx-gpu` with `--runtime onnx-cpu` for the CPU arm, ORT 1.31.0,
and two workers on the i7-8665U / 32 GiB reference laptop.
Use stopwatch samples from fresh processes without flushing the OS page
cache. `--diagnostics` is enabled for both arms. First acquisition was
excluded. Raw reports, per-case timings and diff JSON are in
`/tmp/opencode/m3-inference/runs131/`; the local driver `run.mjs`, initializer
audit `inspect.mjs` and aggregation script `summarize.mjs` are one directory
up. The measured `nqt` and `nqt-bench` SHA-256 digests were
`140ecd79aa650825ad3263bd4440961a012b3625cd752aaaccefb239cf15ad11` and
`cf4733e1c0fcc2a3cf134ddd158903c1accd74df7547bfea23f452970df0068d`,
respectively (base `7300724` plus the WS2 implementation, before Linux
hardware probing was added to `onnx-auto`).

```sh
bench=target/release/nqt-bench
out=/tmp/opencode/m3-inference/repro
mkdir -p "$out"
export NQT_MIN_COSINE=0.81
cargo test --locked --release -p nqt-local --features onnx --test reference_model -- --ignored --nocapture

# Repeat the fixture three times per runtime; rotate the arm order.
/usr/bin/time -f '%e %U %S %M' -o "$out/fixture-candle.time" \
  "$bench" "$NQT_MODEL_DIR" 2 --runtime candle --diagnostics \
  --create-index "$out/fixture-candle-index" --out "$out/fixture-candle.json"
# Run with candle-streaming (same assets) and onnx-cpu (NQT_ONNX_MODEL_DIR)
# in separate fresh index directories, then use compare-reports.mjs.

reference=/tmp/opencode/m3-runs/reference/wiki-index
"$bench" "$NQT_MODEL_DIR" 2 --runtime candle --diagnostics \
  --dataset datasets/public-wiki --set calibration --reuse-index "$reference" \
  --out "$out/wikical-candle.json"
/usr/bin/time -f '%e %U %S %M' -o "$out/wikical-onnx.time" \
  "$bench" "$NQT_ONNX_MODEL_DIR" 2 --runtime onnx-cpu --diagnostics \
  --dataset datasets/public-wiki --set calibration --create-index "$out/wiki-onnx" \
  --out "$out/wikical-onnx.json"
node scripts/compare-reports.mjs "$out/wikical-candle.json" "$out/wikical-onnx.json"
# Repeat both with --set held-out and --reuse-index on both indexes.
```

For cold CLI timings, prepare the fixture corpus index once for each runtime
family using `nqt index --offline`, then run `nqt query --offline --json
--timings` in separate processes for the first six queries in
`crates/nqt-bench/fixtures/cases.json`. Use both Candle loaders against
the same Candle index and record `/usr/bin/time` and stderr JSON for each
process. The measured run copied the two fresh fixture benchmark indexes
to the per-root CLI index paths instead of re-embedding.

## CPU resource results

The fixture has 13 sources and 17 unique vectors. Each of three fresh
processes per runtime built the index, ran a no-change sync with a fresh engine,
then measured 24 warm queries. Three-run ranges are `min / median / max`;
percentile rows show the range of the three per-run percentiles.

| Fixture metric | Buffered Candle | ONNX CPU | Streaming Candle |
|---|---:|---:|---:|
| Full sync, s | 12.61 / 12.65 / 13.17 | 9.74 / 9.82 / 9.95 | 12.32 / 12.55 / 12.92 |
| Index throughput, vectors/s | 1.29 / 1.34 / 1.35 | 1.71 / 1.73 / 1.75 | 1.32 / 1.35 / 1.38 |
| Index embedding stage, s (includes init) | 10.70 / 10.76 / 10.95 | 7.89 / 7.96 / 8.18 | 10.42 / 10.68 / 10.97 |
| Model initialization, s | 5.46 / 5.54 / 5.63 | 6.25 / 6.26 / 6.29 | 5.09 / 5.30 / 5.67 |
| Warm embedding p50, ms | 69 / 71 / 73 | 24 / 27 / 30 | 67 / 68 / 73 |
| Warm embedding p95, ms | 87 / 90 / 107 | 29 / 40 / 40 | 83 / 84 / 88 |
| Warm end-to-end p50, ms | 70.78 / 72.60 / 74.75 | 25.42 / 28.59 / 32.07 | 68.72 / 69.16 / 75.06 |
| Warm end-to-end p95, ms | 88.63 / 92.01 / 108.86 | 30.19 / 41.39 / 41.74 | 85.08 / 85.20 / 89.53 |
| Whole-process wall, s | 14.91 / 15.08 / 17.82 | 11.16 / 11.16 / 11.45 | 14.73 / 14.92 / 15.19 |
| Whole-process CPU, s (user + system) | 17.13 / 17.44 / 18.01 | 12.82 / 12.83 / 13.36 | 17.10 / 17.25 / 17.47 |
| Peak RSS, MiB | 1195.72 / 1196.23 / 1196.33 | 1577.66 / 1577.77 / 1577.83 | 788.00 / 788.04 / 788.30 |

All runs initialized the model once to embed 17 vectors, then initialized
zero models on unchanged sync. All three fixture indexes were 155,648 bytes.
Candle assets total 487,724,985 bytes; ONNX assets 487,351,240 bytes.
The loader holds only about 5 KiB of fixture source text and 306 KiB of
public source text, too small to explain the observed RSS differences.

The fresh public ONNX sync was 135.80 s for 273 vectors (2.01 vectors/s);
whole-process wall/CPU/RSS was 137.72 s / 256.53 s / 1578 MiB. The
3,780,608-byte index matched the reused Candle index size. The archived
WS0 Candle sync took 522.65 s; this is a single-run comparison across builds.
On the current reused indexes, held-out warm embedding p50/p95
was 61/87 ms for Candle and 23/30 ms for ONNX (22 samples each, first
query excluded); end-to-end was 65.96/92.29 ms and 27.53/34.87 ms.

Cold CLI measurements used six fresh processes per runtime, one per
fixture query. Values are `min / p50 / max`; nearest-rank p95 is the
maximum with six samples.

| Cold CLI metric | Buffered Candle | ONNX CPU | Streaming Candle |
|---|---:|---:|---:|
| Process wall, s | 7.27 / 7.34 / 7.56 | 8.17 / 8.20 / 8.34 | 6.81 / 7.09 / 7.14 |
| Process CPU, s (user + system) | 7.30 / 7.36 / 7.59 | 8.17 / 8.20 / 8.36 | 6.84 / 7.11 / 7.17 |
| Model initialization, s | 5.38 / 5.42 / 5.67 | 6.26 / 6.30 / 6.45 | 5.00 / 5.15 / 5.28 |
| Peak RSS, MiB | 1197.20 / 1197.40 / 1197.50 | 1578.90 / 1579.16 / 1579.36 | 750.35 / 750.48 / 750.61 |

The pinned ORT crate's desktop prebuilt list covers Linux GNU and Windows
MSVC on x86-64/ARM64, and macOS ARM64; some packages include additional
providers. The WebGPU prebuilt list covers Linux GNU and Windows MSVC
on x86-64, and macOS ARM64. Only Linux x86-64 was exercised here. The
GPU-enabled Linux binaries used for CPU timing were about 53 MiB (`nqt`)
and 48 MiB (`nqt-bench`), plus the 11.9 MiB Dawn library.
Driver support and device limits determine GPU eligibility at runtime.
The CPU-only ONNX build also returned the same offline query result without
Dawn on its library path. Candle does not require the native ORT package.

## GPU validation

The initial ORT 1.24.2 trial ran a query on WebGPU but crashed at process
exit, and the no-driver probe hung and was stopped. Its results are archived
under `/tmp/opencode/m3-inference/runs/` and `ort124-gpu/`. ORT 1.31.0
returned results and exited cleanly on the laptop's Intel UHD 620 with the
hardware Vulkan driver selected, and used ORT CPU when the Vulkan driver was
hidden. A software-only Vulkan probe initially selected WebGPU on llvmpipe;
the Linux hardware probe excludes those adapters before starting WebGPU.

With the hardware probe in place, the default and Intel-only driver runs
reported `webgpu`. The no-driver and llvmpipe-only runs reported `cpu`.
All four offline CLI runs returned identical JSON and exited cleanly.
A fresh WebGPU fixture run indexed all 17 vectors and matched the ONNX CPU
results and scores on all 24 cases. Its largest shared cosine difference
was `1.31e-7`. Its warm query p50 was 37.8 ms in one run (24 samples);
this is a functional check, with no GPU speedup established. ORT can still
run unsupported graph operators on CPU within a WebGPU session. See
`gpu-*.{stdout,stderr,time}`, `fixture-onnx-auto.json` and
`fixture-gpu.diff.json` in `runs131/`.

Test offline queries with `--runtime onnx-auto --timings`;
on Linux run the same query normally, with
`VK_DRIVER_FILES=/nonexistent VK_ICD_FILENAMES=/nonexistent`, and with
`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json` if Mesa llvmpipe is
installed. Compare stdout and the `inference_device` timing field.

## Recommendation

Keep buffered Candle CPU as the default for M3 comparisons. Advance
streaming Candle to WS7 validation: it keeps the same model and index
format and cuts peak fixture RSS by 34%. Recheck at 1k before selecting the
final default loader. ONNX CPU reduced median warm fixture embedding by
62% and median full sync by 22%, but increased cold wall time by 12% and
peak fixture RSS by 32%, exceeding both frozen limits.
Keep `onnx-auto` opt-in. Before considering automatic GPU use in a default
build, benchmark it on supported hardware and verify the native package on
the other desktop targets. The optional experiments fit the existing
embedding and index configuration boundaries; no ADR was needed.

## WS3 — Frozen model comparison

Test whether small INT8 reduces resource use with acceptable quality loss,
and whether base FP32 improves Czech ↔ English retrieval. Compare each E5
precision pair on ONNX CPU with two workers, batch cap four and native E5
prefixes, 512-token budget, masked mean and L2 normalization. Keep the WS2
search, ranking, candidate limits, cutoff, source-byte overlap and duplicate
rules. The small FP32 Candle result at the actual 0.81 default remains the
promotion reference. Measure all E5 arms at 0.81; across model sizes this is
a fixed-gate diagnostic because their score distributions need not match.

Screen on public calibration. For each model and precision independently,
sweep 0.70–0.92 in 0.02 steps plus 0.81 using compatible indexes. Use the M2
rule: at most two false abstentions, then maximize byte-weighted precision,
P@3 and rank-1 in that order; prefer lower gate on an exact tie. Record an
empty admissible set if applicable. Confirm the fixed gate and any frozen
candidate gate on public held-out and the separate M1 fixture. Require no
held-out byte-weighted precision loss without explicit justification and
no increases in false abstention on either confirmation set. Report recall
and false positives. Advance an arm to 1k if it passes those checks and
improves cross-language rank-1 or reduces at least one median fixture
resource cost by 15%, without a regression above 10% in cold wall or RSS
versus the product reference. A same-runtime win can still be useful even
if it falls short of promotion.

Keep first download out of measurements. Use three fresh fixture runs per
arm and six cold CLI samples, rotating arm order; report warm retained
latency from the fixture runs. Use public fresh-build timing as a single
supplemental sample per new arm. Report absolute counts and per-slice
quality from the span scorer, and compare diagnostics separately from the
relevance gate.

Screen EmbeddingGemma FP32 and Q4 using the pinned community ONNX export,
its sentence output, 768 dimensions and full 2048-token budget. This is a
model plus native-preprocessing comparison, and 0.81 is diagnostic only.
Use a separate 0.30–0.80 grid in 0.05 steps (and 0.81), given the publisher's
lower example cosine scores. Apply the same freeze and confirmation rules.

### WS3 asset provenance and preprocessing

The E5 releases are public and MIT-licensed. Pin the [small snapshot][small]
used by WS2 and [base snapshot][base] at
`d128750597153bb5987e10b1c3493a34e5a4502a`. The publisher added the small
INT8 export in `6a0d452a575215f80b8f66276dd4ee5d504942c6` and the base INT8
in `e0d62dd7632e96646b12e10acddd523a170d8b32`. Both pinned snapshots
contain their FP32 counterpart and native tokenizer.

`audit-e5-export.mjs` checked each pair's complete graph input and output
signatures, named initializer dimensions, unchanged initializer bytes and
the reconstruction of every changed initializer using the graph's INT8
scales and zero points. Small had 123 unchanged and 75 quantized
initializers, base 122 unchanged and 75 quantized. The largest reconstruction
error was 0.500005 and 0.500002 quantization steps, respectively. Both replace
96 `MatMul` nodes with `DynamicQuantizeLinear` / `MatMulInteger` paths and
dequantize three embedding tables. INT8 here describes those graph
computations; the pooled vectors and index storage are still FP32.
The `avx512_vnni` filename identifies the exporter configuration. ORT's
CPU provider ran the small and base graphs on the AVX2 reference laptop;
other CPU architectures and desktop platforms were not measured.

Small FP32 and INT8 use the exact same `tokenizer.json`. Base FP32 and INT8
share the base tokenizer. All four run the same Rust input path: `query: `
and `passage: `, special tokens, right padding (ID 1), a 512-token inclusive
budget and right truncation for queries. Each pair feeds the same token IDs
and attention masks; small also accepts segment IDs, while the base graphs
generate zero segment IDs internally. The host masked-mean-pools the token
output and L2-normalizes it. Small returns 384 dimensions and base returns
768.

The [community EmbeddingGemma export][gemma] is public at
`5090578d9565bb06545b4552f76e6bc2c93e4a66`; Google's
[upstream weights](https://huggingface.co/google/embeddinggemma-300m)
require access agreement. Both are under the
[Gemma terms](https://ai.google.dev/gemma/terms); the community model card
identifies the upstream base. This confirms export provenance and local
integrity, without claiming tensor equality with Google's checkpoint.
Both community variants use the same tokenizer, its native BOS/EOS, pad
ID 0, `task: search result | query: `, and `title: none | text: `.
The engine still includes Markdown heading context in the document text.
Use up to 2048 tokens with right query truncation, and the graph's
normalized `sentence_embedding` (all 768 dimensions).

The pinned-model probes use a padded passage batch and short queries in
Czech, English and mixed language, plus a repetitive query truncated to the
model budget. All probes had the expected dimension and unit norm within
`1e-5`. Cosine between FP32 and quantized short-input vectors ranged from
0.9930 to 0.9980 for small, 0.9049 to 0.9619 for base and 0.9498 to 0.9799
for Gemma. At the truncated stress input, cosine was 0.9513, 0.9223
and 0.8113, respectively. Gemma Q4 failed the initial 0.90 agreement
check on this input. The test now treats short-input agreement as a smoke
check and reports the long-input drift separately; Q4 is not numerically
equivalent to FP32 on long inputs.

| Runtime label | Total verified asset bytes | Weight payload SHA-256 |
|---|---:|---|
| `onnx-cpu` | 487,351,240 | `ca456c06b3a9505ddfd9131408916dd79290368331e7d76bb621f1cba6bc8665` |
| `onnx-small-int8` | 135,429,554 | `dd476dd0c2514e9b9be83aeb3853fac0763e0bdf4a71645407587d77c48a2d88` |
| `onnx-base` | 1,127,141,744 | `84a4d426f7e87a6bf5bf195f0bae2c4a7d15f675b23ca96f42fab8326d7a77aa` |
| `onnx-base-int8` | 295,769,071 | `2523551878658b305550d8759443822dbfda9ed9c8012ef2c354ba2c5b9de503` |
| `onnx-gemma` | 1,255,324,332 | `ef835ae565d8695236652475903078e8ed794c7c35faf1164d78ec3238e8a88d` |
| `onnx-gemma-q4` | 217,568,394 | `599962c3143b040de2dd05e5975be3e9091dd067cacc6a8f7186e3203bab9e02` |

For Gemma, the table lists the external weight payload digest; the
graph SHA-256 is `ea91fd315a7c152d427d231746f0f811a1ac93beaba656abfdf2b24e091265e4`
for FP32 and `ad1dfee81a70f7944b9b9d1cc6e48075b832881cf33fab2f2b248be78f3f0043`
for Q4. The tokenizer digests are recorded in the source pins and every
benchmark JSON. The CLI can provision through its verified cache or
accept files in their original relative layout with `--model-dir
… --offline`. The loader passes authenticated Gemma weight bytes to ORT
rather than having ORT reopen the external file. The trade-off is that
the buffered bytes contribute to cold memory use.

Index and embedding identity include the repository, revision, graph
digest, external payload digest when present, tokenizer hash, preprocessing,
normalization and dimensions. Switching variants requires a separate index
or explicit rebuild. Candle and WS2 ONNX FP32 retain their existing identities.
The experiment uses the existing embedding boundary and optional ONNX
feature; no ADR was needed.

[small]: https://huggingface.co/intfloat/multilingual-e5-small/tree/614241f622f53c4eeff9890bdc4f31cfecc418b3
[base]: https://huggingface.co/intfloat/multilingual-e5-base/tree/d128750597153bb5987e10b1c3493a34e5a4502a
[gemma]: https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/tree/5090578d9565bb06545b4552f76e6bc2c93e4a66

### Reproduce WS3

From `nqt-next-rust/`, use the WS2 FP32 asset directories and indexes
described above. The driver accepts `NQT_MODEL_DIR`, `NQT_ONNX_MODEL_DIR`,
`WS3_CANDLE_INDEX` and `WS3_ONNX_INDEX` to override those paths. Build the
CPU-only ONNX feature:

```sh
cargo build --locked --release -p nqt-cli -p nqt-bench --features onnx
node scripts/prepare-public-wiki.mjs --validate

pins=/tmp/opencode/m3-models
export NQT_MODEL_DIR=/tmp/opencode/m2-model
export NQT_ONNX_MODEL_DIR=/tmp/opencode/m3-inference/assets
export WS3_SMALL_ASSETS="$pins/small"
export WS3_BASE_ASSETS="$pins/base"
export WS3_GEMMA_ASSETS="$pins/gemma"
fetch() {
  local dir=$1 repo=$2 rev=$3
  shift 3
  mkdir -p "$dir/onnx"
  for asset in "$@"; do
    curl -fL "https://huggingface.co/$repo/resolve/$rev/$asset" -o "$dir/$asset" || return 1
  done
}
q8=onnx/model_qint8_avx512_vnni.onnx
fetch "$WS3_SMALL_ASSETS" intfloat/multilingual-e5-small \
  614241f622f53c4eeff9890bdc4f31cfecc418b3 tokenizer.json "$q8"
fetch "$WS3_BASE_ASSETS" intfloat/multilingual-e5-base \
  d128750597153bb5987e10b1c3493a34e5a4502a tokenizer.json onnx/model.onnx "$q8"
fetch "$WS3_GEMMA_ASSETS" onnx-community/embeddinggemma-300m-ONNX \
  5090578d9565bb06545b4552f76e6bc2c93e4a66 tokenizer.json \
  onnx/model.onnx onnx/model.onnx_data onnx/model_q4.onnx onnx/model_q4.onnx_data

node scripts/audit-e5-export.mjs "$NQT_ONNX_MODEL_DIR/onnx/model.onnx" "$WS3_SMALL_ASSETS/$q8"
node scripts/audit-e5-export.mjs "$WS3_BASE_ASSETS/onnx/model.onnx" "$WS3_BASE_ASSETS/$q8"
cargo test --locked --release -p nqt-local --features onnx --test reference_model \
  -- --ignored --nocapture --test-threads=1

out="$pins/repro"  # fresh output directory
node scripts/run-model-experiment.mjs screen "$out"
node scripts/run-model-experiment.mjs confirm "$out"
node scripts/run-model-experiment.mjs resources "$out"
node scripts/compare-reports.mjs "$out/held-onnx-cpu-0.81.json" "$out/held-onnx-small-int8-0.81.json"
node scripts/calibrate-thresholds.mjs "$out"/held-*.json "$out"/fixture-*.json
```

`screen` builds the new public indexes once and sweeps on a retained
engine, recording only quality at the extra calibration gates. `confirm`
uses the saved `finalists.json`; the separate report at the selected gate
includes the full per-case diagnostics. `resources` runs fresh fixture
builds and then cold offline CLI queries, with `/usr/bin/time` writing
wall/user/system/RSS beside each report. Run timed arms serially and away
from build/test jobs. The optional `scale` command takes the finalist
runtime labels and creates fresh real-model CLI indexes on the generated
unmutated 1k corpus, three times per selected arm. Pass an explicit
reference label as well when collecting a paired 1k comparison.

### WS3 quality

The public calibration set has 29 answerable and six unanswerable cases.
At 0.81 the two small FP32 references match. There are 280 occurrences and
273 unique vectors in each of the E5 indexes; chunking and the raw FTS5
candidate order are unchanged across E5 arms.

| Calibration, gate 0.81 | Rank-1 | P@3 | Byte-weighted precision | Coverage / span recall | NDCG | Missed | False abstentions | False positives |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Small FP32 (Candle and ONNX) | 13/29 | 0.241 | 0.01542 | 0.690 / 0.690 | 0.714 | 9/29 | 1/29 | 5/6 |
| Small INT8 | 15/29 | 0.241 | 0.01444 | 0.690 / 0.690 | 0.693 | 9/29 | 1/29 | 5/6 |
| Base FP32 | 14/29 | 0.230 | 0.01707 | 0.690 / 0.690 | 0.614 | 9/29 | 1/29 | 5/6 |
| Base INT8 | 17/29 | 0.241 | 0.01158 | 0.680 / 0.678 | 0.723 | 9/29 | 0/29 | 6/6 |
| Gemma FP32 and Q4 | 14/29 | 0.184 | 0.00851 | 0.517 / 0.517 | 0.565 | 14/29 | 4/29 | 4/6 |

| Calibration slice, gate 0.81 | Small FP32 rank-1 / coverage | Small INT8 | Base FP32 | Base INT8 | Gemma FP32 and Q4 |
|---|---:|---:|---:|---:|---:|---:|
| Czech | 4/5 / 1.00 | 4/5 / 1.00 | 4/5 / 1.00 | 5/5 / 0.95 | 3/5 / 0.60 |
| English | 2/5 / 1.00 | 3/5 / 1.00 | 1/5 / 1.00 | 3/5 / 1.00 | 5/5 / 1.00 |
| Czech → English | 1/5 / 0.20 | 1/5 / 0.20 | 1/5 / 0.20 | 1/5 / 0.20 | 0/5 / 0.00 |
| English → Czech | 0/5 / 0.20 | 0/5 / 0.20 | 0/5 / 0.20 | 0/5 / 0.20 | 0/5 / 0.00 |
| Mixed-language | 4/4 / 1.00 | 4/4 / 1.00 | 4/4 / 1.00 | 4/4 / 1.00 | 3/4 / 1.00 |
| Normalization | 2/5 / 0.80 | 3/5 / 0.80 | 4/5 / 0.80 | 4/5 / 0.80 | 3/5 / 0.60 |

At 0.81, small INT8 changed the score on 15/35 calibration cases,
without changing which cases abstained or contained a judged span.
`bridge-statues-erected` and `bridge-stone-laying` moved the first relevant
answer from rank 2 to rank 1: the relevant passage kept its semantic and
lexical rank, but competing passages moved. In `vltava-length-mouth`,
extra candidates entered and the relevant result dropped from rank 2 to 3
despite keeping semantic rank 1. Changes in distractor order and admission
also changed the number of unjudged bytes returned. The cross-language
case `prague-population` illustrates the distinction: the cosine of the
best judged candidate rose from 0.7943 to 0.8010, but it remained below the
gate. The per-case reports break out semantic order, admission and
FTS5/RRF changes.

Base INT8 admitted more distractors at the fixed gate; the three extra
rank-1 hits versus base FP32 are all same-language. It traded roughly a
third of byte-weighted precision for those gains, and all six unanswerable
calibration queries returned results. The calibration rule selected 0.88
for base INT8, versus 0.82 for base FP32 and 0.84 for both small precisions.

| Calibration, independently selected gates | Gate | Rank-1 | P@3 | Byte-weighted precision | Coverage / span recall | NDCG | Missed | False abstentions | False positives |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Small FP32 (Candle and ONNX) | 0.84 | 13/29 | 0.230 | 0.01784 | 0.611 / 0.609 | 0.772 | 11/29 | 2/29 | 4/6 |
| Small INT8 | 0.84 | 15/29 | 0.230 | 0.01715 | 0.611 / 0.609 | 0.749 | 11/29 | 2/29 | 4/6 |
| Base FP32 | 0.82 | 13/29 | 0.230 | 0.01767 | 0.646 / 0.644 | 0.599 | 10/29 | 1/29 | 5/6 |
| Base INT8 | 0.88 | 14/29 | 0.218 | 0.01614 | 0.611 / 0.609 | 0.737 | 11/29 | 2/29 | 5/6 |
| Gemma FP32 | 0.55 | 14/29 | 0.253 | 0.01055 | 0.759 / 0.759 | 0.745 | 7/29 | 2/29 | 5/6 |
| Gemma Q4 | 0.60 | 12/29 | 0.230 | 0.01029 | 0.690 / 0.690 | 0.770 | 9/29 | 2/29 | 4/6 |

Gemma FP32 and Q4 matched at the E5 gate because no semantic candidate in
either arm cleared 0.81 on calibration. Their meaningful semantic comparison
is at calibrated or matched lower gates. For Q4, 0.60 narrowly beat 0.50 on
the frozen precision objective (0.010289 vs 0.010272); 0.50 had two more
rank-1 hits, five more answerable cases with a hit and one more false
positive. No held-out result was used to choose between them.

| Calibration rank-1 · coverage, selected gate | Czech | English | Czech → English | English → Czech | Mixed | Normalization |
|---|---:|---:|---:|---:|---:|---:|
| Small FP32 0.84 | 5/5 · 0.95 | 2/5 · 1.00 | 0/5 · 0.00 | 0/5 · 0.00 | 3/4 · 1.00 | 3/5 · 0.80 |
| Small INT8 0.84 | 5/5 · 0.95 | 3/5 · 1.00 | 0/5 · 0.00 | 0/5 · 0.00 | 3/4 · 1.00 | 4/5 · 0.80 |
| Base FP32 0.82 | 4/5 · 0.95 | 1/5 · 1.00 | 1/5 · 0.20 | 0/5 · 0.00 | 3/4 · 1.00 | 4/5 · 0.80 |
| Base INT8 0.88 | 5/5 · 0.95 | 3/5 · 1.00 | 0/5 · 0.00 | 0/5 · 0.00 | 3/4 · 1.00 | 3/5 · 0.80 |
| Gemma FP32 0.55 | 4/5 · 0.80 | 3/5 · 1.00 | 1/5 · 0.60 | 0/5 · 0.40 | 3/4 · 1.00 | 3/5 · 0.80 |
| Gemma Q4 0.60 | 4/5 · 0.80 | 3/5 · 1.00 | 1/5 · 0.20 | 0/5 · 0.40 | 3/4 · 1.00 | 1/5 · 0.80 |

#### Held-out and M1 confirmation

The held-out set has 21 answerable and two unanswerable cases. All arms at
both gates had **0/21 false abstentions**. The calibrated gates are shown
separately from the fixed 0.81 comparison.

| Held-out | Gate | Rank-1 | P@3 | Byte-weighted precision | Coverage / span recall | NDCG | Missed | False positives |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Small FP32 (Candle and ONNX) | 0.81 | 8/21 | 0.222 | 0.01219 | 0.762 / 0.762 | 0.176 | 5/21 | 2/2 |
| Small INT8 | 0.81 | 8/21 | 0.238 | 0.01170 | 0.810 / 0.810 | 0.176 | 4/21 | 2/2 |
| Base FP32 | 0.81 | 8/21 | 0.222 | 0.01148 | 0.667 / 0.667 | 0.176 | 7/21 | 2/2 |
| Base INT8 | 0.81 | 7/21 | 0.159 | 0.01013 | 0.667 / 0.667 | 0.222 | 7/21 | 2/2 |
| Gemma FP32 and Q4 | 0.81 | 8/21 | 0.159 | 0.00854 | 0.667 / 0.667 | 0.352 | 7/21 | 2/2 |
| Small FP32 (Candle and ONNX), calibrated | 0.84 | 7/21 | 0.206 | 0.01347 | 0.667 / 0.667 | 0.176 | 7/21 | 1/2 |
| Small INT8, calibrated | 0.84 | 7/21 | 0.222 | 0.01269 | 0.667 / 0.667 | 0.176 | 7/21 | 1/2 |
| Base FP32, calibrated | 0.82 | 7/21 | 0.222 | 0.01261 | 0.667 / 0.667 | 0.176 | 7/21 | 2/2 |
| Base INT8, calibrated | 0.88 | 7/21 | 0.175 | 0.01155 | 0.619 / 0.619 | 0.222 | 8/21 | 2/2 |
| Gemma FP32, calibrated | 0.55 | 7/21 | 0.190 | 0.00813 | 0.667 / 0.667 | 0.352 | 7/21 | 2/2 |
| Gemma Q4, calibrated | 0.60 | 9/21 | 0.175 | 0.00854 | 0.667 / 0.667 | 0.352 | 7/21 | 2/2 |

| Held-out rank-1 · coverage | Czech | English | Czech → English | English → Czech | Mixed | Normalization |
|---|---:|---:|---:|---:|---:|---:|
| Small FP32 0.81 | 3/3 · 1.00 | 1/3 · 1.00 | 1/4 · 0.50 | 0/4 · 0.25 | 1/3 · 1.00 | 2/4 · 1.00 |
| Small INT8 0.81 | 3/3 · 1.00 | 1/3 · 1.00 | 1/4 · 0.50 | 0/4 · 0.50 | 1/3 · 1.00 | 2/4 · 1.00 |
| Base FP32 0.81 | 3/3 · 1.00 | 1/3 · 1.00 | 1/4 · 0.25 | 0/4 · 0.00 | 1/3 · 1.00 | 2/4 · 1.00 |
| Base INT8 0.81 | 3/3 · 1.00 | 1/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.25 | 0/3 · 0.67 | 3/4 · 1.00 |
| Gemma FP32 and Q4 0.81 | 2/3 · 1.00 | 2/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.00 | 1/3 · 1.00 | 3/4 · 1.00 |
| Small FP32 and INT8 0.84 | 3/3 · 1.00 | 1/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.00 | 1/3 · 1.00 | 2/4 · 1.00 |
| Base FP32 0.82 | 3/3 · 1.00 | 1/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.00 | 1/3 · 1.00 | 2/4 · 1.00 |
| Base INT8 0.88 | 3/3 · 1.00 | 1/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.00 | 0/3 · 0.67 | 3/4 · 1.00 |
| Gemma FP32 0.55 | 2/3 · 1.00 | 2/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.00 | 1/3 · 1.00 | 2/4 · 1.00 |
| Gemma Q4 0.60 | 3/3 · 1.00 | 2/3 · 1.00 | 0/4 · 0.25 | 0/4 · 0.00 | 1/3 · 1.00 | 3/4 · 1.00 |

During held-out confirmation:

- Small INT8 at 0.81 recovered the English → Czech `sun-age` answer at
  rank 10: cosine moved from 0.8043 to 0.8128 and crossed the gate,
  improving coverage. `vltava-through-prague-typo` moved from fourth to
  third through lexical evidence, improving P@3. The overall passage
  precision fell. `smetana-mavlast-deaf` stayed admitted but moved from
  rank 9 to 10.
- Base FP32 at 0.82 returned the `castle-largest-ancient` span at rank 3
  through lexical evidence after its semantic score fell below the gate.
  Base INT8 at 0.81 admitted it but ranked its semantic candidate 12th,
  yielding rank 4. Both lost `smetana-moldau-movement`, a Czech → English
  rank-2 hit at the reference gate: base FP32 had the candidate below its
  gate; base INT8 dropped it from the top 50. Base INT8 also lost the
  mixed-language `sunlight-travel-time` hit from the final list, even
  with lexical rank 1, amid a much larger admitted candidate pool.
- At Gemma's calibrated gates, `castle-largest-ancient` stayed below
  semantic admission and appeared at rank 8 through lexical evidence.
  Both Smetana cross-language answers stayed below the gate. Q4's
  additional rank-1 hit over the reference came from same-language and
  normalization changes net of losing the Czech → English rank-1 hit.
  Gemma's longer chunks dilute byte-weighted precision. Moving to the
  calibrated gates did not restore the reference coverage.

`*.diff.json` and `*.judgment-deltas.json` record the full per-slice
metrics, scores and the admission/rank changes for each changed case
(see [raw inventory](m3-measurements.md#ws3--models-and-quantization)).
All deterministic differences in the small precision pair occurred with
identical chunks; Gemma comparisons against E5 also change the returned
source spans and the lexical index.

| M1 fixture | Gate | Rank-1 | P@3 | Byte-weighted precision | Coverage / span recall | Missed | False abstentions | False positives |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Small FP32 (Candle and ONNX) | 0.81 | 14/20 | 0.233 | 0.11652 | 0.700 / 0.700 | 6/20 | 2/20 | 2/4 |
| Small INT8 | 0.81 | 14/20 | 0.250 | 0.10194 | 0.750 / 0.750 | 5/20 | 1/20 | 1/4 |
| Base FP32 | 0.81 | 12/20 | 0.233 | 0.16633 | 0.700 / 0.700 | 6/20 | 4/20 | 1/4 |
| Base INT8 | 0.81 | 15/20 | 0.283 | 0.02466 | 0.900 / 0.900 | 2/20 | 0/20 | 3/4 |
| Gemma FP32 and Q4 | 0.81 | 9/20 | 0.167 | 0.06425 | 0.500 / 0.500 | 10/20 | 8/20 | 1/4 |
| Small FP32 and INT8, calibrated | 0.84 | 11/20 | 0.200 | 0.21029 | 0.600 / 0.600 | 8/20 | 7/20 | 1/4 |
| Base FP32, calibrated | 0.82 | 9/20 | 0.183 | 0.16946 | 0.550 / 0.550 | 9/20 | 7/20 | 1/4 |
| Base INT8, calibrated | 0.88 | 10/20 | 0.200 | 0.05835 | 0.600 / 0.600 | 8/20 | 5/20 | 1/4 |
| Gemma FP32 / Q4, calibrated | 0.55 / 0.60 | 9/20 | 0.167 | 0.06425 | 0.500 / 0.500 | 10/20 | 8/20 | 1/4 |

All calibrated arms abstained on the flagship `hosting-cost` case. Small
INT8 still ranked it first at 0.81. Its fixture coverage gain at that gate
came with additional returned bytes overall. Base INT8's broader admission
at 0.81 reduced misses from six to two, with one additional
unanswerable case returning results and a large passage precision loss.
Gemma's calibrated gates admitted a few more candidates on M1 (four total
for FP32 and three for Q4), without changing the judgment metrics at 0.81.

### WS3 resources

Single fresh public builds (two workers). The machine also ran
validation work during these builds; the three fixture repeats are the
resource comparison. Public corpus loader text is about 306 KiB.

| Runtime | Full sync, s | Vectors/s | Whole-process wall / CPU, s | Peak RSS, MiB | Index bytes |
|---|---:|---:|---:|---:|---:|
| Small INT8 | 212.93 | 1.28 | 214.92 / 276.69 | 684 | 3,780,608 |
| Base FP32 | 479.02 | 0.57 | 483.05 / 857.60 | 3,160 | 4,071,424 |
| Base INT8 | 338.17 | 0.81 | 341.02 / 660.65 | 1,027 | 4,071,424 |
| Gemma FP32 | 625.95 | 0.27 | 631.46 / 1,187.10 | 3,249 | 3,190,784 |
| Gemma Q4 | 688.23 | 0.24 | 693.24 / 1,270.86 | 766 | 3,190,784 |

Gemma's native token budget yielded 172 chunk occurrences and 167 unique
vectors, so its lower database size reflects chunk count despite doubling
the reference embedding dimensions. It still took longer to index.

The fixture has 13 sources and about 5 KiB of loaded source text. Each
arm ran three fresh processes, with 24 retained-engine queries per run.
All arms initialized once during full sync and zero times during
unchanged sync. E5-small embedded 17 vectors into a 155,648-byte index;
E5-base also embedded 17, using 180,224 bytes. Gemma embedded 12 into
143,360 bytes. The ranges below are min / median / max across three runs.

| Runtime | Full sync, s | Vectors/s | Whole-process wall, s | Whole-process CPU, s | Peak RSS, MiB |
|---|---:|---:|---:|---:|---:|
| Small Candle FP32 | 12.54 / 12.97 / 13.06 | 1.30 / 1.31 / 1.36 | 14.98 / 15.44 / 15.53 | 17.36 / 17.56 / 17.91 | 1192.14 / 1192.14 / 1192.64 |
| Small ONNX FP32 | 10.04 / 10.23 / 10.41 | 1.63 / 1.66 / 1.69 | 11.55 / 11.67 / 11.87 | 13.35 / 13.41 / 13.41 | 1574.04 / 1574.09 / 1574.59 |
| Small INT8 | 5.18 / 5.49 / 5.51 | 3.09 / 3.10 / 3.28 | 6.33 / 6.65 / 6.72 | 7.43 / 7.64 / 7.95 | 628.79 / 629.08 / 629.25 |
| Base FP32 | 22.18 / 22.51 / 25.39 | 0.67 / 0.76 / 0.77 | 24.69 / 25.50 / 28.44 | 31.21 / 32.41 / 33.50 | 3160.00 / 3160.02 / 3160.49 |
| Base INT8 | 10.32 / 10.34 / 11.72 | 1.45 / 1.64 / 1.65 | 12.34 / 12.41 / 14.05 | 16.94 / 16.96 / 18.09 | 1026.14 / 1026.19 / 1026.53 |
| Gemma FP32 | 29.35 / 29.36 / 30.77 | 0.39 / 0.41 / 0.41 | 33.00 / 33.06 / 34.00 | 40.61 / 41.15 / 41.32 | 3248.62 / 3249.04 / 3249.09 |
| Gemma Q4 | 15.74 / 16.37 / 16.59 | 0.72 / 0.73 / 0.76 | 19.13 / 19.61 / 19.97 | 27.19 / 27.86 / 28.37 | 708.02 / 708.04 / 708.61 |

Percentile columns show the range of the three per-run percentiles.
Warm timings exclude model initialization; the sync initialization times
are shown separately.

| Runtime | Sync init, s | Warm embedding p50, ms | Warm embedding p95, ms | Warm end-to-end p50, ms | Warm end-to-end p95, ms |
|---|---:|---:|---:|---:|---:|
| Small Candle FP32 | 5.57 / 5.58 / 5.66 | 68 / 73 / 74 | 91 / 92 / 96 | 69.83 / 74.70 / 75.33 | 92.85 / 94.07 / 97.31 |
| Small ONNX FP32 | 6.36 / 6.41 / 6.52 | 23 / 26 / 28 | 29 / 34 / 37 | 25.66 / 27.84 / 30.02 | 30.87 / 36.16 / 38.55 |
| Small INT8 | 1.87 / 1.97 / 2.07 | 18 / 19 / 19 | 22 / 25 / 27 | 19.52 / 20.19 / 20.40 | 23.50 / 26.62 / 28.50 |
| Base FP32 | 14.82 / 14.85 / 14.89 | 69 / 83 / 91 | 89 / 113 / 119 | 70.29 / 84.88 / 93.18 | 90.42 / 114.58 / 120.36 |
| Base INT8 | 4.16 / 4.27 / 5.20 | 51 / 52 / 57 | 66 / 69 / 70 | 53.12 / 53.45 / 58.84 | 68.37 / 71.30 / 72.29 |
| Gemma FP32 | 17.24 / 17.65 / 17.68 | 105 / 120 / 129 | 133 / 149 / 157 | 107.73 / 121.33 / 130.71 | 134.53 / 151.27 / 158.49 |
| Gemma Q4 | 3.83 / 3.85 / 3.89 | 118 / 118 / 120 | 144 / 153 / 161 | 119.90 / 120.09 / 121.76 | 146.04 / 154.45 / 162.72 |

Cold CLI queries used six separate offline processes per arm with an
existing index and cached model files. The OS page cache was left in
place. These are min / median / max; nearest-rank p95 is the max with six
samples.

| Runtime | Process wall, s | Process CPU, s | Model init, s | Peak RSS, MiB |
|---|---:|---:|---:|---:|
| Small Candle FP32 | 7.35 / 7.50 / 7.65 | 7.37 / 7.54 / 7.68 | 5.46 / 5.52 / 5.56 | 1192.48 / 1192.79 / 1193.05 |
| Small ONNX FP32 | 8.27 / 8.33 / 8.35 | 8.28 / 8.34 / 8.36 | 6.33 / 6.39 / 6.40 | 1574.36 / 1574.73 / 1574.88 |
| Small INT8 | 3.67 / 3.73 / 3.84 | 3.68 / 3.74 / 3.85 | 1.87 / 1.90 / 1.96 | 629.04 / 629.56 / 629.91 |
| Base FP32 | 16.83 / 17.00 / 18.88 | 16.88 / 17.05 / 18.95 | 14.75 / 14.91 / 16.70 | 3159.64 / 3160.16 / 3160.44 |
| Base INT8 | 5.85 / 6.02 / 6.46 | 5.88 / 6.07 / 6.49 | 3.84 / 4.04 / 4.17 | 1026.01 / 1026.29 / 1026.79 |
| Gemma FP32 | 20.64 / 20.79 / 20.83 | 20.72 / 20.87 / 20.91 | 17.33 / 17.40 / 17.50 | 3248.90 / 3249.40 / 3249.62 |
| Gemma Q4 | 6.95 / 7.08 / 7.16 | 7.03 / 7.16 / 7.23 | 3.75 / 3.87 / 3.95 | 725.45 / 725.67 / 725.96 |

### WS3 decision

**Keep multilingual-e5-small FP32 on Candle at 0.81.** No new arm
improved held-out cross-language rank-1 in either direction. On this set,
the best Czech → English result remained 1/4 and the best English → Czech
result stayed at 0/4. The small sample limits what these counts can establish.

- **Small INT8** is the best resource trade-off for an opt-in experiment.
  Versus small ONNX FP32 it reduced asset bytes by 72%, median CLI cold
  wall by 55%, and median fixture peak RSS by 60%. Median fixture sync
  was 46% faster and warm end-to-end about 27% faster. The single public
  build took longer than the archived WS2 FP32 build, so the small-fixture
  throughput gain does not establish a general indexing win. At 0.81,
  held-out passage precision fell from 0.01219 to 0.01170 despite better
  coverage. At 0.84 it passed held-out precision but failed M1 abstention.
- **Base FP32** improved passage precision at its calibrated gate on
  held-out, at the cost of coverage, one rank-1 hit, five extra M1 false
  abstentions and about 2.65× the Candle reference peak RSS. **Base INT8**
  compressed the assets and cut median cold wall by 65% relative to base
  FP32. Its held-out passage precision fell below the default at both
  gates, and no cross-language rank-1 results improved.
- **Gemma Q4** reduced asset bytes by 83% and fixture peak RSS by 78%
  relative to Gemma FP32; warm latency was essentially the same. Both
  Gemma variants lost passage precision and abstained on eight fixture
  queries after calibration. Q4's extra held-out rank-1 hit came with no
  cross-language recovery. The long-input drift and the larger native
  chunks are relevant when comparing it with E5.

No candidate met the frozen screen for a fresh real-model 1k build; no
such run was started. Reopen that measurement if a candidate preserves
held-out passage precision and fixture abstention while improving
cross-language ranking or demonstrating a worthwhile resource reduction
under the cold and RSS limits. Carry streaming Candle into WS7 as already
recommended in WS2.

Rust formatting, workspace tests, Clippy, ONNX/WebGPU/SQLite feature tests
and local pinned-model probes passed. Each arm's three resource runs had
identical per-case quality and returned passages. A redacted sweep matched
the primary gate's quality, and reusing a small INT8 index with the FP32
runtime was rejected. The root `pnpm run fix` / `pnpm run check` gates
were blocked by existing Biome findings in the public-wiki preparation
script and other unchanged files; the two new Node scripts passed Biome.
