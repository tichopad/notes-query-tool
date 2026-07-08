# notes-query-tool

A local-first CLI for indexing and searching Markdown notes. It combines three search channels — vector similarity, full-text search, and trigram matching — into a single ranked result list. Everything runs on your machine: the database is an embedded Postgres (PGLite) and embeddings are computed locally, so no notes ever leave your computer without you knowing.

## Installation

Requires **Node.js >= 24**.

```sh
npm install -g @tichopad/notes-query-tool
```

This installs the `nqt` command. The first `load` downloads the embedding model from Hugging Face; subsequent runs use the cached copy.

## Quick start

```sh
# Index your notes
nqt load --glob "notes/**/*.md"

# Search them
nqt query --vector "what did I decide about hosting?" --fulltext "hosting decision"
```

## Usage

### `nqt load`

Indexes Markdown files into the database. Files are chunked, embedded, and stored.

```sh
nqt load --glob "notes/**/*.md"
nqt load --base work --glob "work-notes/**/*.md"
```

### `nqt query`

Searches indexed notes. Both queries are required:

- `--vector` / `-v` — a natural-language query for semantic (embedding) search.
- `--fulltext` / `-f` — a keyword query for full-text search. Supports PostgreSQL websearch syntax: `OR`, `-word`, `"exact phrase"`.

Optional flags:

- `--trigram` / `-g` — a separate plain-text query for the trigram channel. When omitted, the trigram channel reuses the `--fulltext` value. Use this when `--fulltext` contains websearch syntax (`OR`, `-word`, quotes) that would corrupt trigram scoring.
- `--trigram-mode` / `-t` — trigram operator: `strict` (default, precise — fewer but higher-confidence matches) or `word` (looser — better recall).
- `--base` — the base to search in (see below).

```sh
# Full flags
nqt query --vector "Who is my girlfriend and what does she like?" --fulltext "girlfriend interests hobbies"

# Short aliases
nqt query -v "What are my long-term career goals?" -f "career goals plans"

# Split --fulltext (websearch syntax) from --trigram (plain text)
nqt query -v "async programming patterns" -f "javascript OR python" -g "javascript"

# FTS with phrase exclusion; trigram stays clean
nqt query -v "nutrition advice" -f '"meal prep" -fast food' -g "meal prep"
```

### `nqt drop`

Deletes a base and all of its indexed data.

```sh
nqt drop --base work          # prompts for confirmation
nqt drop --base work --force  # no prompt, useful for scripting
```

## Bases

A **base** is a named, isolated collection of notes. Every indexed file belongs to exactly one base, and queries are scoped to a single base — results from one base never appear in another.

The default base is named `default`. Pass `--base <name>` to any command to use a different one. A base is created automatically on first load; querying a base that doesn't exist exits with an error.

```sh
nqt load --base work --glob "work-notes/**/*.md"
nqt load --base personal --glob "personal/**/*.md"

nqt query --base work -v "project deadlines" -f "deadline project"
```

## Search channels

Three channels run in parallel on every query and are fused by weighted score (vector 0.3 / FTS 0.4 / trigram 0.3):

- **Vector** — dense cosine similarity on chunk embeddings. Best for semantic / paraphrase queries.
- **FTS** — PostgreSQL full-text search via `tsvector`/`websearch_to_tsquery`. Supports websearch syntax: `OR`, `-word`, `"exact phrase"`. Best for keyword matching.
- **Trigram** *(experimental)* — `pg_trgm` word-distance matching on raw chunk content via `strict_word_similarity` (default) or `word_similarity`. Uses the `--trigram` text (or `--fulltext` if not specified). Best for proper nouns and lexical queries that FTS tokenisation misses.

The trigram threshold is fixed at 0.3.

## Data location

The database lives in `$XDG_DATA_HOME/nqt/` (defaults to `~/.local/share/nqt/`). To reset it — e.g. after a schema change — delete the directory and re-index:

```sh
rm -rf ~/.local/share/nqt/
nqt load --glob "notes/**/*.md"
```

## Development

**Prerequisites:** Node.js >= 24, pnpm >= 10

Run the CLI from source with `pnpm run dev` — it accepts the same commands and flags as the installed `nqt` binary:

```sh
pnpm run dev load --glob "testdata/**/*.md"
pnpm run dev query -v "semantic query" -f "keyword query"
```

Lint, type-check, and test with:

```sh
pnpm run check
```

### Ad-hoc SQL queries

Run arbitrary SQL against the local PGLite DB:

```bash
pnpm run db:query "SELECT id, path FROM notes LIMIT 5"
# or via stdin
pnpm run db:query <<'SQL'
SELECT count(*) FROM chunks;
SQL
```

Output is terse TSV designed for agents/scripts. Vector columns are abbreviated. Row output capped at 200 rows (override with `DB_QUERY_LIMIT`). Multi-statement input supported.
