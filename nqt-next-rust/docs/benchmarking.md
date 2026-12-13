# Benchmarking plan

Compare configurations through the same public engine used by the CLI. Keep raw measurements alongside summaries. A relevant filename alone is never a successful match.

## Data and judgments

1. **Handcrafted:** small, deterministic regressions including a long file with the right file but wrong paragraph, duplicate excerpts, malformed Markdown, rare identifiers, literal filters and unanswerable questions.
2. **Public:** reproducible real-world Czech and English documents, varied lengths and distractors. Record provenance, license and revision.
3. **Private:** external user-supplied collections and judgments kept local. Keep text, paths, queries and identifying reports out of shared artifacts.

Use synthetic scaling data for load tests only. Cover both language directions, same-language queries, mixed sentences, vague paraphrases, typos, missing diacritics and Czech inflections. Track counts per slice.

Annotate original source spans separately from documents. Record query, optional hints and filters, stable source identity, source revision, exact ranges and optional relevance grades. Validate annotations against the source before scoring. An explicitly unanswerable case has no relevant spans; an unjudged query is not a negative. Keep tuning cases separate from held-out evaluation.

## Proposed measurement protocol

- Score ranked passages against source spans, independent of chunk boundaries. For example, a whole article containing the relevant sentence has full answer coverage but low passage precision. A disjoint excerpt from that article earns neither.
- Report relevant text covered and the share of returned text relevant, using a documented common offset unit. Count overlapping coverage once. Match duplicate results through any attributed occurrence without awarding extra rank credit.
- Track early precision, first relevant rank, recall and graded ranking where labels permit. Report false positives on unanswerable cases and false abstentions on answerable cases separately. Define cutoffs and overlap rules before comparing variants; freeze them for a comparison.
- Measure full indexing, no-change sync, small edits, moves and rebuilds. Record wall time, CPU time, peak resident memory, inference work, throughput and index size. Record GPU usage when applicable.
- Separate fresh-process CLI latency from repeated engine latency. Report model initialization and end-to-end time; distinguish process startup from filesystem cache state. Exclude first download from steady-state measurements and report it separately.
- Record build revision, hardware, model revision and precision, backend, worker limits, tokenizer, chunking, ranking and thresholds. Report file count, text bytes, tokens, chunks and unique vectors. Repeat runs and show variability and latency percentiles with sample counts.

## Experiment order

1. Capture the reference pipeline and a small case set in M1. Run an early exact Rust versus `sqlite-vec` comparison once repeatable measurements exist, first in M3. Use identical vectors and filters. Check nearest-neighbor agreement, latency, memory, ingest cost, index size and platform support.
2. Compare direct Candle with ONNX Runtime on equivalent inputs and weights. Check embedding agreement before interpreting timings. Consider `ort-candle` if useful. Separately compare model size and quantization, including the original EmbeddingGemma baseline where feasible.
3. Vary chunk sizes, overlap, heading enrichment, hierarchical retrieval and context expansion. Compare semantic-only and lexical-only diagnostics, semantic-first scoring, independent candidate retrieval, RRF, weighted fusion and conditional neural reranking.
4. Investigate fuzzy matching or approximate vector indexes only against measured gaps. Keep exact search as the nearest-neighbor reference. Compare the Node tool on shared inputs where feasible, documenting query differences.

Change one factor at a time. Report quality and resource trade-offs together, including regressions and inconclusive runs. Record why a default changed or stayed the same.
