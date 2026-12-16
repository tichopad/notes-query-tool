# nqt Rust rewrite

Find precise, attributable passages in local Markdown and text, even when the query is vague or in another language. The [Node.js CLI](../src/) and [viability experiment](../poc-rust/) are references, not compatibility requirements.

## Linux quick start

### 1. Build the native CLI

Install [stable Rust and Cargo](https://rustup.rs/) and a C compiler
(`sudo apt install build-essential` on Debian/Ubuntu). From the repository
root, run:

```sh
cd nqt-next-rust
cargo build --locked --release -p nqt-cli
nqt="$PWD/target/release/nqt"
"$nqt" --help
```

`"$nqt"` points directly to the Rust binary in this shell, so you can
test it alongside an existing `nqt` command. It runs on CPU by default.

### 2. Index your notes

Change the path below. For a quick first test, pick a small folder.

```sh
notes="$HOME/notes"
"$nqt" index --root "$notes"
```

In a terminal, `index` and `index --rebuild` show file progress, elapsed
time, estimated time remaining, and embeddings generated and reused.
The ETA is based on files processed, so large notes can skew it.
Progress goes to stderr; redirect stdout to save the JSON report:

```sh
"$nqt" index --root "$notes" > report.json
```

Use `--no-progress` to skip the display and the initial file count.
Both are skipped automatically when stderr isn't a terminal.

The first index downloads and verifies about 488 MB of model files.
Notes and queries stay local. On the [reference laptop](docs/m3-measurements.md#ws7-results),
1,000 files took about 32 minutes to index, and a fresh CLI query took
about seven seconds.

The CLI scans `.md`, `.markdown` and `.txt` files recursively. It skips
hidden entries and common dependency folders. Use `.nqtignore` in the
notes folder for Git-style exclusions; `.gitignore` doesn't apply.

### 3. Search and update

```sh
"$nqt" query --root "$notes" "Why did we change hosting?"
"$nqt" query --root "$notes" "Proč jsme změnili hosting?" --limit 3
"$nqt" query --root "$notes" "Hosting costs" --hint AWS --require Hetzner --exclude draft
"$nqt" query --root "$notes" "Hosting costs" --offline --json --timings
```

`--hint` influences ranking. `--require` and `--exclude` match literal
text in the returned passage, ignoring case and diacritics. All three
can be repeated. `--json` prints results to stdout; `--timings` writes
timings to stderr. Source ranges are half-open UTF-8 byte offsets.

**After editing, moving or deleting notes**, run the same index command
again. It updates the index incrementally. Queries only read the last
indexed version.

```sh
"$nqt" index --root "$notes"
```

Inside your notes folder or its subfolders, you can omit `--root` to
use the nearest indexed ancestor. Use `index --rebuild` if the CLI
reports an incompatible index.

### Local storage and offline use

With default Linux paths, indexes live in `~/.local/share/nqt/indexes/`
and the shared model cache in `~/.cache/nqt/models/`. Use `--offline`
to prevent downloads after setup. To use files you already have, pass
`--model-dir /path/to/model` to both commands. The directory must contain
the [three pinned files](docs/m2-baseline.md#reproduce-the-m2-reports).
Use `--index-dir` on both commands to override the index location.

### Try the GPU on Linux x86-64

The GPU option uses ONNX Runtime with WebGPU and needs a working hardware
Vulkan driver. From `nqt-next-rust/`, build a separate copy and restore
the default CPU binary:

```sh
cargo build --locked --release -p nqt-cli --features onnx-gpu
cp target/release/nqt target/release/nqt-gpu
cargo build --locked --release -p nqt-cli
```

In the shell where you'll test, point Linux at the Dawn library downloaded
by the pinned build. Use a separate index so your Candle index stays usable.

```sh
dawn="${XDG_CACHE_HOME:-$HOME/.cache}/ort.pyke.io/dfbin/x86_64-unknown-linux-gnu/28903773a7a8fcde725f3f599d406692e947a0c1356e3d39d6dae41d6452f959"
export LD_LIBRARY_PATH="$dawn${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
gpu="$PWD/target/release/nqt-gpu"
notes="$HOME/notes"  # Change this
idx="${XDG_DATA_HOME:-$HOME/.local/share}/nqt/onnx-indexes"

"$gpu" index --root "$notes" --index-dir "$idx" --runtime onnx-auto
"$gpu" query --root "$notes" --index-dir "$idx" --runtime onnx-auto --timings "Why did we change hosting?"
```

The first index downloads the ONNX model. Check the query's timing JSON:
`"inference_device":"webgpu"` means WebGPU was selected; `"cpu"` means
it fell back to CPU. Some operations can still run on CPU with WebGPU.
If you see a fallback, check `vulkaninfo --summary` for a hardware device.

For a CPU comparison, reuse the **same ONNX index** and query:

```sh
"$gpu" query --root "$notes" --index-dir "$idx" --runtime onnx-cpu --timings "Why did we change hosting?"
```

Compare `command_ms` and `model_initialization_ms` separately. Each CLI
invocation loads the model, so a GPU may not make a single query faster.
See [GPU validation](docs/m3-inference.md#gpu-validation) for prior results.

### Optional inference runtimes

The default is `candle-streaming` on CPU. It uses the same assets and
indexes as the buffered `--runtime candle` reference. No rebuild is
needed to switch between them. See the [M3 handoff](docs/m3-baseline.md).
To try ONNX Runtime, build
with `-p nqt-cli --features onnx` and use `--runtime onnx-small-int8` for
INT8 or `--runtime onnx-cpu` for FP32. Use the same runtime for indexing and
querying. Use a separate `--index-dir`, or explicitly rebuild.

On supported GPU builds (`-p nqt-cli --features onnx-gpu`), use
`--runtime onnx-auto` to try WebGPU and fall back to ONNX CPU. ONNX CPU
and auto use the same index and model files. `query --timings` reports the
selected execution device. See [WS2 setup](docs/m3-inference.md#setup)
for native library and offline asset provisioning.

## Design guide

- [PRD](PRD.md) and [milestone roadmap](docs/roadmap.md) — scope and exit checks.
- [Domain glossary](CONTEXT.md) — shared vocabulary.
- [Requirements](docs/requirements.md) — behavior, examples and provisional budgets.
- [M1 baseline](docs/m1-baseline.md) — verification, measurements and handoff.
- [Benchmarking](docs/benchmarking.md) — evidence for changing defaults.
- Decisions: [portable engine](docs/adr/0001-portable-engine.md), [local index lifecycle](docs/adr/0002-local-index.md), [semantic retrieval](docs/adr/0003-semantic-retrieval.md).

## Cargo workspace

| Crate | Responsibility |
|---|---|
| `nqt-core` | Portable text processing, indexing rules, query and result types, ranking and evaluation logic |
| `nqt-local` | Reusable engine integrating SQLite, local inference and persistent state |
| `nqt-cli` | Directory discovery, exclusions, model acquisition and command output |
| `nqt-bench` | Dataset loading, experiment execution, measurements and reports |

The CLI and benchmark runner both use the local engine, which depends on the core. Keep desktop dependencies out of the core. The first portability check is a WebAssembly build of the core, not a browser release.
