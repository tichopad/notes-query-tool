# nqt Rust rewrite

**Status: design agreed; implementation has not started.** Start each session with the [PRD](PRD.md) and the [milestone roadmap](docs/roadmap.md). Work on one milestone at a time.

Find precise, attributable passages in local Markdown and text, even when the query is vague or in another language. The [Node.js CLI](../src/) and [viability experiment](../poc-rust/) are references, not compatibility requirements.

## Design guide

- [Domain glossary](CONTEXT.md) — shared vocabulary.
- [Requirements](docs/requirements.md) — behavior, examples and provisional budgets.
- [Benchmarking](docs/benchmarking.md) — evidence for changing defaults.
- Decisions: [portable engine](docs/adr/0001-portable-engine.md), [local index lifecycle](docs/adr/0002-local-index.md), [semantic retrieval](docs/adr/0003-semantic-retrieval.md).

## Planned Cargo workspace

| Crate | Responsibility |
|---|---|
| `nqt-core` | Portable text processing, indexing rules, query and result types, ranking and evaluation logic |
| `nqt-local` | Reusable engine integrating SQLite, local inference and persistent state |
| `nqt-cli` | Directory discovery, exclusions, model acquisition and command output |
| `nqt-bench` | Dataset loading, experiment execution, measurements and reports |

The CLI and benchmark runner both use the local engine, which depends on the core. Keep desktop dependencies out of the core. The first portability check is a WebAssembly build of the core, not a browser release.
