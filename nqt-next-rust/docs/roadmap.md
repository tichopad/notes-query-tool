# One milestone per session

Start with the [PRD](../PRD.md), [requirements](requirements.md) and previous handoff. Implement only the requested milestone. End with evidence, reproducible commands, known gaps and the next starting point. Stop before the next milestone.

## M1 — Working retrieval engine

**Entry:** agreed design and empty Rust starter. No dependency on Node state.

Build the four-crate workspace and a usable CPU-only vertical slice. Implement the [requirements](requirements.md) with the PRD reference pipeline. Include a small annotated baseline and enough instrumentation to distinguish discovery, embedding, retrieval and startup costs. Use provisional relevance gating; calibration belongs in M2.

**Exit checks**

- Exercise indexing and querying through the engine with real SQLite and a pinned local model. Demonstrate cold and warm runs, offline reuse and a portable-core WebAssembly build check.
- Show correct passages and exact locations for mixed and cross-language cases, duplicate attribution, hints, hard filters and an unanswerable example.
- Demonstrate unchanged, edited, moved, deleted and excluded files, incomplete scans, interruption recovery and safe incompatible rebuilds. Show no model initialization on no-change runs.
- Record small-set retrieval and resource baselines, including misses. Report platform coverage and budget gaps explicitly.

**Handoff:** runnable engine, commands, fixture judgments, reference configuration, measurements and limitations. Defer alternative backends and tuning.

## M2 — Reproducible evaluation

**Entry:** M1 workflow and baseline are reproducible.

Build the [benchmarking protocol](benchmarking.md) around the engine. Support public and private corpora, source-span annotation validation, controlled scaling and repeatable comparisons.

**Exit checks**

- Show that a wrong passage in the right file fails and excessive context reduces passage precision. Verify graded, duplicate and unanswerable cases.
- Publish reproducible public dataset preparation, per-language quality reports and separate threshold calibration and held-out results. Demonstrate private input support without committing personal data.
- Measure cold/warm retrieval, full and incremental indexing, memory and CPU at the agreed scales. Document any machine limits and incomplete runs.
- Establish comparison criteria from baseline variance and the precision-first objective.

**Handoff:** versioned datasets or acquisition instructions, report commands, baseline reports, thresholds and prioritized experiments.

## M3 — Evidence-driven optimization

Follow the [M3 plan and phase tracker](m3-plan.md) across sessions.

**Entry:** M2 comparisons reproduce with fixed inputs and evaluation rules.

Start with `sqlite-vec` versus exact Rust search. Compare inference backends and models, then prioritize chunking, fusion and reranking using measured gaps. Keep changes isolated.

**Exit checks**

- Report vector search results and backend/model trade-offs with quality, cold and warm latency, indexing cost, memory and portability evidence.
- Evaluate the highest-priority retrieval alternatives and explain any deferred experiments. Retain the reference where no improvement is supported.
- Recheck chosen defaults on held-out data, document regressions and rerun lifecycle and portability checks after changes.

**Handoff:** decision record, reproducible comparisons, selected defaults and remaining risks.
