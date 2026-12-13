# Store a rebuildable SQLite index per knowledge base

PGLite and its distribution dependencies made the original tool harder to ship. SQLite with FTS5 keeps metadata, text, locations and embeddings in one transactional database per knowledge base, without requiring a vector extension. Source files remain authoritative.

Explicit synchronization permits a stale index between runs but keeps query latency predictable. Commit ordinary updates incrementally with atomic file replacement; stage incompatible rebuilds separately to avoid mixing embedding spaces or losing the last usable index.
