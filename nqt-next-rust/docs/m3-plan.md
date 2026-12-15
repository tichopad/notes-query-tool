# M3 — Experiments and optimization

**Goal:** Identify which changes improve retrieval quality or resource use enough to replace the reference implementation. Keeping every default is a valid outcome if the evidence supports it.

**Next step:** WS7 — final validation and handoff. Freeze the original M2
reference against the streaming Candle loader carried forward from WS2,
with the retained retrieval defaults from WS3–WS6, before running
held-out, fixture and resource validation.

## Phase tracker

Work one phase per session. Start with this tracker and the previous phase's evidence. At the end of each session, update the status, check off completed work, link the results, and replace **Next step** with the exact point to resume. Record blockers and incomplete runs even if the phase stays open.

| Phase | Status | Decision, evidence or blocker |
|---|---|---|
| [WS0 — Experiment harness](#ws0--experiment-harness) | Complete | [Reference repeat and all M2 comparisons matched](m3-measurements.md#runs). |
| [WS1 — Vector search](#ws1--vector-search) | Complete | [Retain exact Rust](m3-vector-search.md#evidence-and-decision): sqlite-vec matched results and sped up queries, but exceeded 10k incremental sync and rebuild cost limits. |
| [WS2 — Inference runtimes](#ws2--inference-runtimes) | Complete | [Keep Candle as the default](m3-inference.md#recommendation). ONNX CPU matched retrieval and reduced warm latency, but used more memory. Carry streaming Candle into final validation; WebGPU with CPU fallback is opt-in. |
| [WS3 — Models and quantization](#ws3--models-and-quantization) | Complete | [Retain small FP32 at 0.81](m3-inference.md#ws3-decision). Small INT8 cut cold latency and memory, but reduced held-out passage precision. No arm improved held-out cross-language rank-1 or qualified for 1k. |
| [WS4 — Chunking and passage precision](#ws4--chunking-and-passage-precision) | Complete | [Results and decision](m3-retrieval.md#ws4-results). No arm promoted: 256-token chunks won the calibration screen but failed held-out confirmation (−9.5pp coverage, cross-language losses). Reference retained. |
| [WS5 — Fusion and abstention](#ws5--fusion-and-abstention) | Complete | [Diagnosis, results and decision](m3-retrieval.md#ws5--miss-diagnosis-before-any-ranking-change). Reference retained: fusion arms trade rank-1 zero-sum, IDF admission gains precision but its M2-rule gates (0.82/0.84) are fixture-vetoed. Candidate recall for WS6: 27/29 @ depth 20, 29/29 @ 50; misses are admission-gated. |
| [WS6 — Conditional neural reranking](#ws6--conditional-neural-reranking) | Complete (deferred) | [Feasibility screen](m3-retrieval.md#ws6-results-and-decision): rank-1 ceiling 20/29 vs 13/29, with only one cross-language gain and none in Czech → English. |
| [WS7 — Final validation and handoff](#ws7--final-validation-and-handoff) | Pending | |

Mark a phase complete when its exit check has evidence. For a deferral, record the reason and what would justify reopening it. Stop at the phase boundary.

## Starting point

Read the [PRD](../PRD.md), [roadmap](roadmap.md), [requirements](requirements.md), [benchmarking protocol](benchmarking.md) and [M2 handoff](m2-baseline.md). The [M2 calibration](m2-calibration.md), [resource measurements](m2-measurements.md) and [M1 regression fixture](m1-baseline.md) provide the comparison anchors.

The reference uses CPU-only Candle, multilingual-e5-small FP32, 384 dimensions, two workers, exact Rust vector search, reciprocal rank fusion (RRF) and a **0.81 relevance threshold**.

| M2 observation | Measurement |
|---|---|
| Cross-language retrieval | 0% held-out rank-1 hits in both directions at 0.84 |
| Passage precision | 1.35% byte-weighted precision on held-out at 0.84 |
| Unanswerable questions | 4/6 calibration cases returned results at 0.84 |
| Cold CLI query at 1k | 7.3 s median, including about 5.4 s model initialization |
| Peak indexing memory at 1k | 1,188 MiB against a provisional 1 GB target |
| Full indexing at 1k | About 99% of elapsed time attributable to the model |

The calibrated **0.84** candidate improved public held-out precision but increased M1 fixture false abstentions from 2/20 to 7/20, including `hosting-cost`. M2 withheld promotion. Compare against the actual 0.81 default and label 0.84 results separately.

## Decision rules

- **Freeze the comparison before running it.** Record the hypothesis, baseline, variant, datasets, scoring cutoffs, span overlap rules, candidate limits, thresholds and promotion criteria. Change one factor at a time.
- **Select on calibration, confirm on held-out.** Use public-wiki calibration for tuning. Freeze finalists before held-out evaluation. Use the M1 fixture as a separate regression check. Report absolute counts: public held-out has only 23 cases, including two unanswerable cases.
- **Prioritize passage precision and early results.** Report byte-weighted precision, rank-1 hits, precision@3, answer coverage, span recall, graded ranking where available, false positives and false abstentions. Include per-language slices and both cross-language directions. Investigate every deterministic quality difference.
- **Default promotion:** require held-out evidence. Retain the reference if passage precision declines without explicit justification. Allow no increase in false abstentions on either public held-out or the M1 fixture. Report false positives and recall losses alongside any gains. Keep relevance admission separate from ranking.
- **Compare like with like.** Use the same hardware, release build settings, worker budget, corpus, query set and embedder unless one is the variable under test. Controlled embeddings measure machinery only; they cannot establish retrieval quality.
- **Measure variability.** Report min/median/max over at least three runs and at least five samples for query latency, including percentiles and sample counts. Compare medians. Treat roughly ±5% on medians and ±15% on individual cases as noise. Cap 100k repeats at two; M2 observed 0.5–9% variation in stage times there.
- **Report costs together.** Include wall and CPU time, peak RSS, index and asset sizes, model initializations, inference work and throughput. Separate cold CLI startup from warm retained-engine queries and first download. Account for the benchmark loader's in-memory corpus before attributing RSS growth to the engine.
- **Keep evidence reproducible.** Save commands, build and model revisions, configuration, hardware, corpus dimensions, raw report locations, summaries, regressions and inconclusive results. Keep private text, queries and paths out of shared artifacts.

## Phase plans

### WS0 — Experiment harness

Make the minimum changes needed to compare configurations through the same engine used by the CLI.

- [x] Follow the [M2 reproduction commands](m2-baseline.md#reproduce-the-m2-reports) from `nqt-next-rust/`. Validate the public dataset and pinned assets, then reproduce the reference results on the current revision. Resolve discrepancies before comparing variants.
- [x] Record the effective configuration in benchmark JSON, including the missing relevance threshold, runtime, precision, model, tokenizer, chunking, search, ranking, worker limits and build revision.
- [x] Support benchmark-only selection of experimental configurations without changing product defaults.
- [x] Allow repeated evaluation against an existing compatible index. Reject incompatible reuse; keep fresh-index timings separate.
- [x] Add a comparison script reporting aggregate, per-slice and per-case differences.
- [x] Capture intermediate semantic and lexical candidate ranks for diagnosing misses. Preserve report redaction.

**Exit:** Two identical reference runs produce identical quality results, and the reports contain enough information to reproduce the configuration.

### WS1 — Vector search

Compare the existing exact Rust scan with `sqlite-vec` exact nearest-neighbor search **before any other optimization**. Keep the Rust scan as the correctness reference behind a small search interface in `nqt-local`.

- [x] Use identical normalized vectors, queries, filters and limits. Capture neighbors **before relevance gating**: controlled vectors rarely clear the semantic gate.
- [x] Preserve the behavior of `crates/nqt-local/src/query.rs`: take the strongest embedding per passage, exclude ineligible passages before applying the candidate limit, retain every duplicate location and break ties deterministically.
- [x] Check neighbor agreement and final result agreement. Explain discrepancies, including numerical differences near ties and thresholds.
- [x] Measure controlled 1k and 10k warm semantic-search and end-to-end latency, ingest, incremental sync, rebuild, peak RSS and index size. Include extension storage and maintenance costs.
- [x] Confirm correctness with real embeddings on judged data under the frozen protocol. Document packaging, dependency and platform implications.

**Exit:** Decide whether the measured benefit justifies the extension's costs. Record the decision in `m3-vector-search.md`.

### WS2 — Inference runtimes

Compare Candle FP32 with ONNX Runtime FP32 using the same multilingual-e5-small weights through `crates/nqt-local/src/embedding.rs`.

- [x] Pin and verify the ONNX assets and record their relationship to the reference weights.
- [x] Confirm identical token IDs, truncation, query/passage prefixes, pooling, normalization and dimensions. Check embedding agreement on Czech, English and mixed-language inputs before interpreting timings.
- [x] Explain any retrieval changes caused by numerical differences.
- [x] Measure cold startup, warm query embedding, indexing throughput, CPU time, memory, offline distribution and platform support. Enforce the same total CPU worker budget.
- [x] Separately compare streaming verification and loading with the current Candle loader. Preserve integrity checks and model-free unchanged sync.
- [x] Check opt-in WebGPU selection and CPU fallback separately from the CPU runtime comparison.

**Exit:** Document input equivalence, numerical differences, resource trade-offs and a runtime recommendation in `m3-inference.md`.

### WS3 — Models and quantization

Target the largest measured quality gap: Czech ↔ English retrieval. Start with a bounded matrix.

| Candidate | Question |
|---|---|
| multilingual-e5-small FP32 | Reference |
| multilingual-e5-small INT8 | What does quantization save and cost? |
| multilingual-e5-base FP32 | Does a larger model in the same family improve retrieval? |
| EmbeddingGemma 300M, if feasible | Does an alternative multilingual architecture help? |
| Best alternative quantized | Can it retain quality at lower resource cost? |

- [x] Check licensing, availability, runtime support and offline provisioning. Pin and verify assets, including quantized revisions.
- [x] Respect each model's native preprocessing and token budget. Isolate index and embedding configuration. Compare precision variants on the same runtime where possible.
- [x] Measure at a fixed gate where scores are comparable. Then calibrate each model independently on calibration data and label those results separately.
- [x] Report both cross-language directions, same-language and mixed-language slices, abstention, cold and warm latency, indexing throughput, peak memory and asset size.
- [x] Apply the screen for the real-model 1k benchmark. No candidate qualified; see the [WS3 decision](m3-inference.md#ws3-decision) for the trade-offs and what would justify reopening.

**Exit:** Identify the best supported quality/resource trade-offs and add the model and precision comparison to `m3-inference.md`.

### WS4 — Chunking and passage precision

Test whether shorter chunks or more selective returned excerpts improve localization without losing answer coverage. Compare each change against the reference in `crates/nqt-core/src/chunk.rs`.

- [x] Compare 256-token and 128-token budgets separately against the reference.
- [x] Test limited overlap for answers split across boundaries.
- [x] Compare heading enrichment on and off.
- [x] Test sentence-level passage extraction while keeping retrieval granularity fixed.
- [x] Preserve short documents, contiguous exact source text, Unicode ranges and duplicate attribution. Apply literal filters to the final excerpt.
- [x] Report passage precision, coverage, rank-1 hits, indexing cost, vector count and database size.

**Exit:** Document which changes improve localization, their coverage costs and the recommendation in `m3-retrieval.md`.

### WS5 — Fusion and abstention

Diagnose every missed calibration case before changing ranking. Record whether the relevant passage never entered either candidate list, ranked too low, failed the relevance gate or carried excessive context.

- [x] Measure candidate recall at the proposed reranking depths. Separate semantic-only and lexical-only diagnostics from product behavior; required inference failure must remain an error.
- [x] Compare equal-weight RRF with semantic-weighted RRF and semantic-first ranking with lexical boosts.
- [x] Separately test IDF-weighted lexical evidence for admission. Investigate the unanswerable cases that persisted even at high cosine thresholds.
- [x] Revisit global threshold transfer using the M2 calibration protocol. Compare false positives and false abstentions together. Freeze the candidate rule before confirmation on both evaluation sets.

**Exit:** Attribute misses to candidate generation, ranking, passage selection or admission. Record the results and recommended rules in `m3-retrieval.md`.

### WS6 — Conditional neural reranking

Use WS5 candidate recall to decide whether reranking can recover enough missed top results. A reranker cannot retrieve a passage absent from its input.

- [x] Estimate the maximum possible rank-1 improvement from the bounded candidate set. If insufficient, record the evidence and defer.
- Otherwise pin one small, locally runnable multilingual reranker and compare no reranking, unconditional reranking and conditional reranking at a fixed depth. Deferred by the feasibility screen.
- Measure rank-1 hits, precision@3, passage precision, incremental latency and peak memory. Preserve offline operation and explicit inference errors. Neural measurements deferred with the comparison.

**Exit:** Add a measured recommendation or evidence-backed deferral to `m3-retrieval.md`.

### WS7 — Final validation and handoff

- [ ] Combine only individually supported changes. Freeze the complete candidate configuration and promotion rules before comparing with the original M2 reference.
- [ ] Run held-out evaluation and the M1 regression fixture. Report regressions, interactions between changes and the decision for each default.
- [ ] Repeat real-model measurements at 1k and controlled scalability checks at 10k. Stress at 100k where changes affect scaling. Record machine limits and incomplete runs.
- [ ] Recheck unchanged sync without model initialization, edits, moves, deletions, exclusions, embedding reuse, incomplete scans, interruption recovery and safe incompatible rebuilds.
- [ ] Verify offline model reuse, cold and warm queries, inference failures, multilingual attribution, exact offsets, filters, hints, duplicates and abstention.
- [ ] Run the M2 formatting, Clippy, workspace and pinned-model test gates. Repeat the M1 portable-core WebAssembly build check. Report tested and untested platforms.
- [ ] Publish the handoff, selected defaults, remaining risks and next starting point. Link all reports in the tracker.

**Exit:** Every adopted, rejected or deferred experiment has a recorded reason and reproducible evidence. Stop at the M3 boundary.

## Measurement budget

M2 timings on the i7-8665U reference laptop (four cores, eight threads, 32 GB RAM, CPU-only, two workers):

| Workload | Approximate duration |
|---|---:|
| Public dataset, real model, fresh index | 9 min |
| 1k real-model full index | 32 min |
| 10k real-model full index | 5 hours, estimated |
| 100k controlled benchmark | 95 min |

Screen on calibration data and regression checks, shortlist with diagnostics and resource comparisons, then confirm frozen finalists on held-out data and full resource runs. Reuse compatible indexes for query-only comparisons. Run timed measurements serially on a quiet machine. Keep 8 GB systems in mind.

If harness memory obscures an engine comparison, isolate the loader's contribution or measure a streaming loader separately at 10k/100k. M2's loader held about 176 MiB of corpus text at 100k.

## Implementation boundaries

| Area | Responsibility |
|---|---|
| `nqt-core` | Chunking, fusion, portable ranking and evaluation |
| `nqt-local` | Vector search, inference runtimes and model loading |
| `nqt-bench` | Experiment selection, diagnostics, configuration provenance and index reuse |
| `nqt-cli` | Cold-process measurements and selected production defaults |
| `scripts/` | Experiment orchestration and report comparison |
| `docs/` | Measurements, decisions and reproducibility |

Prefer optional Cargo features for experimental native dependencies. Avoid a general plugin framework.

## Deliverables and completion checklist

Keep this plan as the phase tracker. Put detailed evidence in the following documents under `docs/`:

- [x] `m3-vector-search.md` — exact Rust and `sqlite-vec`, compared first.
- [x] `m3-inference.md` — [runtime and loader comparison](m3-inference.md) and [model and quantization comparison](m3-inference.md#ws3--frozen-model-comparison).
- [x] `m3-retrieval.md` — cross-language failures, chunking, fusion, abstention and reranking decision.
- [ ] `m3-measurements.md` — reproduced M2 baseline, resource results, variability, commands and raw report inventory.
- [ ] `m3-baseline.md` — final held-out and fixture results, lifecycle and portability checks, selected defaults, limitations and handoff.
- [ ] `adr/` — record any architectural decisions, or note that none were needed.
