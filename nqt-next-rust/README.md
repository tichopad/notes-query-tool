# nqt Rust rewrite

Find precise, attributable passages in local Markdown and text, even when the query is vague or in another language. The [Node.js CLI](../src/) and [viability experiment](../poc-rust/) are references, not compatibility requirements.

```sh
cargo build --locked --release --workspace
target/release/nqt index --root ~/notes
target/release/nqt query --root ~/notes "Why did we change hosting?"
```

Index explicitly after editing notes. Queries read the existing index. The first
operation that needs inference installs the pinned CPU model in the shared
cache. Source ranges are half-open UTF-8 byte offsets in the indexed revision.

Run from inside a knowledge base to use its nearest indexed ancestor, or pass
`--root`. Use `--index-dir` to choose another index location and `--model-dir`
to supply the pinned model files locally. Set `--offline` to disable downloads.
Run `nqt index --rebuild` to replace an incompatible index.

Queries accept repeatable `--hint`, `--require`, and `--exclude` options.
Required and excluded text match only within the returned passage, ignoring
case and diacritics. Use `--json` for structured output.

### Optional inference runtimes

The default is Candle on CPU. `--runtime candle-streaming` uses the same
assets and indexes with a lower-memory loader. To try ONNX Runtime, build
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
