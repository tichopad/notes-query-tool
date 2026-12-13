# Knowledge base retrieval

Users and agents search local text and Markdown files for information.

## Language

**Knowledge base**:
A collection of local source files searched as a whole. The searcher need not know how the files are organized.

**Knowledge base root**:
The single directory whose supported, non-excluded files, including those in subdirectories, make up a directory-based knowledge base.

**Indexing exclusion**:
A rule that keeps a file or directory out of the knowledge base for every query.

**Index**:
A searchable representation of a knowledge base that can be rebuilt from its source files.

**Synchronization**:
Bringing the index up to date with additions, edits, moves and deletions in the knowledge base. A file missing from an incomplete scan is not evidence of deletion.

**Query**:
A single text request describing what the searcher wants to find. It can stand alone or be accompanied by hints and filters.

**Mixed-language passage**:
A passage that uses more than one language, even within a single sentence.

**Cross-language retrieval**:
Finding relevant passages when the query and the information sought are in different languages.

**Semantic search**:
Finding passages by meaning even when their wording differs from the query. It is the basis of every search in the knowledge base.

**Lexical search**:
Finding passages by the words or phrases they share with the query. It complements semantic search to improve precision.

**Candidate**:
A potential search result found by semantic search, lexical search or both. A passage need not be found by both to be considered for the final ranking.

**Rank fusion**:
Combining separate candidate rankings into a single ordering. A high position in that ordering does not establish that a candidate meets the relevance threshold.

**Hint**:
Optional information that influences ranking without excluding passages.

**Filter**:
A condition that determines whether a passage is eligible for a search result. Required and excluded text apply only to the returned passage, regardless of text elsewhere in its source file.

**Literal match**:
A match for the specified text that ignores case and diacritics. Text filters use literal matches, so alternate word forms, misspellings and synonyms do not count.

**Passage**:
A contiguous excerpt of a single source file, ranging from part of the text to the entire file.

**Source file**:
The complete text or Markdown file from which a passage comes.

**Chunk**:
A portion of a source file considered as a unit during indexing. Identical text at two locations represents two distinct chunks.

**Embedding**:
A numerical representation of text and any context supplied to the model. Chunks anywhere in the knowledge base can share an embedding when both the model input and embedding configuration are identical.

**Search result**:
A passage ranked by relevance to a query. Occurrences with identical passage text form one result listing all source locations. Distinct passages from the same file can rank separately.

**Relevance threshold**:
The minimum relevance an eligible passage needs to be returned. A search can return no results even when passages satisfy every filter.

## Retrieval evaluation

**Benchmark case**:
A query paired with the relevant spans in a knowledge base. A case with no relevant spans tests whether the search returns no results.

**Relevant span**:
A range of source text judged relevant to a particular query, independently of the passages returned by the search. It may have a relevance grade.
