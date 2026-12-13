# Require semantic search while admitting lexical candidates

Users should not have to translate or rewrite vague queries for individual retrieval mechanisms. Lexical-only fallback silently breaks this promise, especially across languages. Require local semantic search for every product query, but let lexical search independently surface exact identifiers missed by semantic retrieval.

Rank passages, not files. Keep the decision to return no results independent of rank: even an irrelevant candidate list has a first place.
