# nqt: local multilingual passage retrieval in Rust

## Problem Statement

I remember why we changed hosting, but not where I wrote it, which language I used or whether I called it AWS or Amazon. I want to ask once, see the passage that answers my question and open the original note if I need context. A filename, a pile of loosely related excerpts or a requirement to write separate search expressions leaves me doing the retrieval work.

The current Node.js tool can exhaust CPU and memory even during incremental indexing. Its small synthetic benchmark rewards finding the right file without checking the passage. That makes it hard to tell whether a faster engine, a different model or a new ranking strategy actually helps.

## Solution

Build a Rust retrieval engine and desktop CLI for local Markdown and plain text. Explicitly synchronize a directory, then ask a single natural-language question. Return ranked source excerpts with every matching location, or nothing when the evidence is weak. Users and agents can add hints and literal constraints without understanding search algorithms.

For example, “Why did we change hosting?” should find “Přešli jsme na Hetzner, protože AWS byl příliš drahý” even in a long, mixed-language journal. A different paragraph in the same journal is not a successful answer.

Deliver the engine first, establish a reproducible evaluation framework second, then optimize against measured quality and resource costs. The product priority is precision among the first results, with recall and abstention measured alongside it.

## User Stories

1. As a note owner, I want to index one directory recursively, so that I can search my whole knowledge base without organizing it first.
2. As a note owner, I want to select a root explicitly or discover it from my working directory, so that I can work without registering named collections.
3. As a user with several knowledge bases, I want independent indexes, so that unrelated notes never appear together.
4. As a writer, I want UTF-8 Markdown and plain text to work despite inconsistent formatting, so that I need not clean up old notes.
5. As a note owner, I want hidden and dependency directories skipped by default, so that unrelated files do not pollute results.
6. As a note owner, I want indexing exclusions independent of version control, so that I control what belongs to the knowledge base.
7. As a user with synced or read-only notes, I want an external index with an optional location override, so that indexing does not modify my notes directory.
8. As a searcher, I want to ask one vague question, so that I do not have to invent separate semantic and keyword queries.
9. As a bilingual user, I want Czech questions to find English passages and vice versa, so that I need not remember the language of a note.
10. As a bilingual writer, I want mixed-language sentences to remain searchable, so that I can write naturally.
11. As a searcher, I want useful results despite typos, missing diacritics and inflection, so that imperfect recall does not defeat search.
12. As a technical user, I want rare identifiers to surface alongside semantic matches, so that a precise term can rescue a missed passage.
13. As an agent, I want to supply optional keyword hints, so that I can improve ranking without excluding differently worded answers.
14. As a searcher, I want to require or exclude literal text, so that I can constrain the excerpts I receive.
15. As a Czech user, I want literal filters to ignore case and diacritics but preserve wording, so that typing without accents stays predictable.
16. As a reader, I want constraints applied to the returned passage alone, so that unrelated sections do not disqualify an answer.
17. As a reader, I want the strongest evidence first, so that I can stop reading early.
18. As a reader, I want passage length to suit the source, so that a relevant short note can be returned whole while a long journal can yield one excerpt.
19. As an agent, I want exact source text and locations, so that I can verify evidence or fetch the full file.
20. As a reader, I want distinct passages from one file ranked separately, so that one document can answer several aspects of a query.
21. As an agent, I want identical passages returned once with all locations, so that duplicates do not waste my context window.
22. As a searcher, I want no results when evidence is insufficient, so that I do not mistake the closest irrelevant text for an answer.
23. As an agent, I want inference failure distinguished from no relevant results, so that I can respond appropriately.
24. As a laptop user, I want explicit synchronization, so that running a query never starts a source scan or reindex.
25. As a note owner, I want edits, additions, moves and deletions reflected after synchronization, so that results track my files.
26. As a note owner, I want incomplete scans to preserve existing entries, so that a temporarily unavailable directory cannot erase my index.
27. As a writer, I want an unchanged synchronization to skip model initialization, so that checking for updates is inexpensive.
28. As a journal writer, I want only changed model inputs embedded, so that appending a paragraph does not reprocess an entire journal.
29. As a user reorganizing notes, I want identical inputs reused across moves, renames and duplicates, so that reorganizing files costs little inference time.
30. As a laptop user, I want bounded memory and adjustable parallelism, so that I can continue working during indexing.
31. As a user interrupted during indexing, I want completed work retained and each file consistent, so that resuming is safe.
32. As a user upgrading the tool, I want incompatible changes explained before rebuilding, so that an upgrade cannot silently trigger hours of work.
33. As a user rebuilding an index, I want the previous compatible index available until replacement, so that I can keep searching.
34. As a privacy-conscious user, I want local inference and storage, so that my queries and notes never leave my device.
35. As a first-time user, I want verified model acquisition and shared caching, so that I need not install the same weights for every knowledge base.
36. As an offline user, I want to supply model files locally, so that I can use the tool without a network connection.
37. As a desktop user, I want CPU-only operation, so that dedicated graphics hardware is unnecessary.
38. As an agent developer, I want a reusable engine session, so that repeated queries avoid paying startup costs each time.
39. As an application developer, I want to supply text independently of desktop file discovery, so that I can reuse retrieval logic on other platforms.
40. As a maintainer, I want relevance judgments tied to original source spans, so that I can compare different chunking strategies fairly.
41. As a maintainer, I want realistic public datasets and local private evaluations, so that improvements generalize beyond synthetic examples.
42. As a maintainer, I want separate quality, abstention and resource measurements, so that I can see what a speed improvement costs users.
43. As a maintainer, I want repeatable cold and warm comparisons at several scales, so that choosing defaults reflects both CLI and agent workloads.

## Implementation Decisions

### Agreed product and architecture

- Build a four-crate Cargo workspace: portable core, local engine, desktop CLI and benchmark runner. The last two use the same local engine. The core owns portable text processing, indexing rules, query and result types, ranking and evaluation logic. Keep source discovery, model acquisition and desktop APIs outside it.
- The engine accepts source content with stable source identities, supports explicit synchronization and accepts repeated queries after opening. The CLI supports index, explicit rebuild and query operations. Consumers may retain the engine; the CLI needs no persistent service.
- Identify each CLI knowledge base by a single directory. Include UTF-8 text and both common Markdown extensions. Apply hidden-entry and dependency exclusions and an optional Git-style ignore file specific to nqt. Do not inherit version-control ignores.
- Keep source files authoritative. Use one rebuildable SQLite database per knowledge base in central application storage by default. Persist source metadata, chunks, source ranges, embeddings, FTS5 lexical data and versioned indexing configuration. Keep embedding identity separate from occurrence identity.
- Reuse embeddings by exact effective input and compatible embedding configuration across the knowledge base. A changed heading can invalidate reuse; a path change alone need not. Preserve reusable work across moves within one synchronization. Bound in-flight work and skip model initialization when nothing needs inference.
- Commit ordinary synchronization in bounded batches with atomic file updates. Never infer deletions from incomplete discovery. Version model revision, tokenization, preprocessing, normalization and chunking. Require explicit incompatible rebuilds, stage replacements separately and keep the previous compatible index usable where available.
- Pin and verify model assets, cache them centrally and allow local provisioning. Keep all note and query processing local. Support CPU-only operation. Require semantic retrieval for product queries; never silently fall back to lexical-only search.
- Let semantic and lexical search independently nominate candidates. Hints are soft relevance signals. Required and excluded text are literal, case- and diacritic-insensitive constraints on the final passage, without fuzzy matching, stemming or synonym expansion.
- Preserve exact source text independently of generated model context. Rank contiguous passages rather than files. Collapse exact duplicate text while retaining every source location. Evaluate relevance separately from rank and allow zero results.

### Reference choices to validate

- Start with direct Candle behind a small embedding interface and multilingual-e5-small. Respect its query and passage prefixes, pooling, normalization, 384 dimensions and 512-token input budget including context and special tokens.
- Keep short documents intact. Prefer Markdown section and paragraph boundaries, then sentences, with a token-bounded fallback. Include heading hierarchy in embedding input. Begin without artificial overlap; returned passages may initially coincide with chunks.
- Store normalized vectors as SQLite binary values. Scan bounded batches in Rust for exact similarity and retain the best candidates. Use this as the nearest-neighbor reference for an early SQLite vector extension comparison.
- Derive lexical terms from the natural-language query using Unicode-aware normalization, tokenization, stop-word handling and relevance weighting. Supplement with hints. Start with reciprocal rank fusion and a separate provisional relevance threshold. Calibrate on judged data.
- Target at most 1 GB peak indexing RAM and two CPU workers by default, including inference concurrency. Optimize for 10,000 files, measure 1,000 and stress 100,000. These are provisional targets; report actual results before setting release gates.

## Testing Decisions

- **Primary boundary: public engine synchronization and query.** Supply notes, synchronize into real temporary SQLite storage, query, reopen and inspect returned text, locations, ordering, errors and recovery. Exercise portable logic and local integration together. Avoid assertions about private functions, SQL layouts or exact floating-point scores.
- Use controlled embeddings through the existing planned embedding interface for deterministic ranking, invalidation and failure scenarios. Include real pinned-model runs for cross-language behavior and resource measurements. A substitute cannot establish multilingual quality.
- Use a small set of CLI checks for discovery, exclusions, model provisioning, offline behavior, explicit rebuilds and cold startup. Check that the portable core builds for WebAssembly early.
- Cover mixed Czech and English, vague paraphrases, identifiers, malformed text, filters, duplicate occurrences, no-answer cases and retrieval failure. Validate offsets against original Unicode source text. Check no-change runs, moves, incomplete scans, interrupted updates and incompatible rebuilds through observable outcomes.
- Follow the Node suite's real database query tests and incremental file-processing scenarios. Extend its retrieval benchmark beyond first relevant filename: a wrong paragraph in the right file must fail, and irrelevant surrounding text must reduce passage precision.
- Exercise the benchmark runner with known judgments. Use independent source-span annotations, optional grades and explicit unanswerable cases. Measure answer coverage, passage precision, early ranking, recall, false positives and false abstentions. Separate calibration from held-out evaluation.
- Use small handcrafted regressions, reproducible public documents and private local corpora. Reserve synthetic bulk data for load testing. Measure fresh CLI and retained-engine latency separately, plus indexing throughput, CPU time, peak memory, index size and accelerator use when applicable. Record hardware, configuration, corpus dimensions and variability.

## Out of Scope

- Answer generation, hosted inference, a query-rewriting language model or a user-facing lexical-only mode.
- File ranking, path query filters, named or multi-root CLI collections, metadata filters, near-duplicate suppression and additional source formats.
- Background watchers, automatic synchronization on query, a daemon or a general plugin framework.
- Initial trigram search, neural reranking, approximate nearest-neighbor indexing or a mandatory vector extension. Later experiments require measured justification.
- Shipping mobile or browser clients, requiring GPU acceleration, preserving the Node CLI syntax or migrating PGLite indexes.

## Further Notes

**Delivery rule:** implement one milestone per session. Stop at its exit checks and record reproducible commands, configuration, measurements, limitations and the next starting point. This specification authorizes planning; implementation starts in a separate session.

1. **M1 — Working retrieval engine.** Deliver the reference workflow, explicit synchronization, embedding reuse, safe rebuilds and a small judged benchmark. Demonstrate offline cold and warm queries, correct multilingual source attribution, filters, deduplication, abstention, interruption recovery and no-change behavior. Capture initial resource numbers and portable-core build results.
2. **M2 — Benchmarking infrastructure.** Starting from M1, deliver reproducible span-based scoring, realistic dataset preparation, private evaluation support, threshold calibration, scale tests and comparable quality and performance reports. Establish comparison criteria from observed variance and user priorities.
3. **M3 — Experiments and optimization.** Starting from M2, compare exact Rust search with sqlite-vec first. Compare Candle and ONNX Runtime with equivalent inputs, then models and quantization. Evaluate chunking, weighted fusion and reranking against measured gaps. Document trade-offs and retain defaults unless held-out evidence supports changes.

The reference laptop has an i7-8665U, four cores, eight threads, 32 GB RAM and Intel UHD 620 graphics. Benchmark CPU-only first and keep 8 GB systems in mind. No latency or quality improvements are claimed before measurement.
