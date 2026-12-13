# Product requirements

These are observable behaviors for the [PRD](../PRD.md). The [roadmap](roadmap.md) defines when to validate them. See the [glossary](../CONTEXT.md) for terminology.

## R1. Select and synchronize a knowledge base

- One directory identifies one independent CLI knowledge base. Accept an explicit root or discover it from the working directory. Search across the whole knowledge base, without file-path query filters.
- Recursively include UTF-8 `.md`, `.markdown` and `.txt`. Tolerate broken Markdown and mixed languages. Skip hidden entries and common dependency directories such as `node_modules` by default. Honor `.nqtignore` using Git-style ignore patterns independently of `.gitignore`.
- Store the index in central application data by default; allow a location override. Support read-only source directories. Other hosts can supply text and source identities directly.
- `nqt index` explicitly synchronizes additions, changes, renames, moves, deletions and exclusions. Never infer deletion from incomplete discovery. `nqt query` reads the existing index without scanning or embedding source files.

## R2. Keep indexing economical and recoverable

- Keep exact source text and offsets separate from enriched model input. A location must identify the matching text in the indexed version, including non-ASCII text.
- Reuse an embedding anywhere in the knowledge base when the effective model input and embedding configuration match. Moving or renaming alone need not cause inference. Changing a heading included in the input can. Preserve reuse across deletes and additions in the same run.
- A no-change synchronization does not initialize the model. Bound queued work and memory independently of total collection size. Default to limited CPU use; permit more parallelism.
- Commit in bounded batches. An interrupted update leaves each file wholly old or wholly new. A subsequent run retains completed work.
- Version model revision, tokenization, preprocessing, normalization and chunking. Report incompatible changes and require explicit `nqt index --rebuild`. Keep the old index queryable with its compatible configuration where available until successful replacement. Reuse compatible work only.

## R3. Retrieve evidence

- Accept one natural-language query. Optional keyword hints influence relevance without excluding candidates. Required and excluded text are hard constraints on the **returned passage**, including any expansion, not on surrounding file text or generated context.
- Match filter text literally, ignoring case and diacritics. `příliš drahý` matches `PRILIS DRAHY` but not `příliš drahá`. No stemming, fuzzy or semantic expansion for filters.
- Support English and Czech queries against either language and mixed passages. Evaluate realistic typos and formatting damage. Semantic retrieval is mandatory; lexical retrieval can contribute unique candidates. Failure to run required inference is an error, not an empty result.
- Prioritize precision near the top while monitoring recall. Return only eligible passages meeting a separately calibrated relevance threshold. An empty list is valid. Do not equate rank with confidence.
- Return contiguous source excerpts, potentially entire files, with source identifiers and locations. Collapse exact duplicate text into one result with all occurrences. Distinct excerpts from the same file may rank independently. Consumers decide whether to read more.

## R4. Run locally

- Automatically acquire a pinned, integrity-checked model on first need or accept local files. Share the cache across knowledge bases. After installation, indexing and querying work offline. Never transmit notes or queries.
- Support cold CLI use and repeated calls through a retained engine. Target Linux, macOS and Windows first. Keep text processing, ranking and evaluation portable.

## Provisional performance targets

Reference machine: i7-8665U, four cores/eight threads, AVX2, 32 GB RAM, Intel UHD 620. Measure CPU-only first, with 8 GB devices in mind. Target at most 1 GB peak indexing RAM and two CPU worker threads by default, including inference concurrency. Measure actual usage; these are hypotheses, not established results.

Optimize for 10,000 files, measure 1,000 and stress 100,000. Growth should cost time and persistent storage rather than proportionally more working memory. Set latency, throughput and quality gates from measured baselines.
