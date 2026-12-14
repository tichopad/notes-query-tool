# M3 WS2 — FP32 inference runtimes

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
