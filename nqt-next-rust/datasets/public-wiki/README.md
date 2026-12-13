# public-wiki dataset

Reproducible evaluation corpus and span-annotated judgments built from real
Wikipedia articles. The data is committed so evaluation works offline; the
committed files are the source of truth.

## Contents

- `corpus/` — Markdown excerpts of Czech and English Wikipedia articles,
  named `<lang>-<topic>-<nn>.md`. cs/en rows with the same topic index cover
  the same subject, which makes cross-language queries natural. Lengths are
  mixed (short, medium, long); longer files contain several sections, so
  "wrong passage in the right file" and "excessive context" cases occur
  naturally.
- `manifest.json` — provenance per corpus file: article title, language,
  pinned revision id, source URL, license, fetch date.
- `cases.json` — judgment cases with slices (`en-to-cs`, `cs-to-en`,
  `mixed-language`, `en`, `cs`, `normalization`) and a calibration / held-out
  split. Each relevant span is an exact substring of the named corpus file
  and must occur exactly once. Empty `relevant` marks an explicitly
  unanswerable case. Grades: 3 directly answers, 2 strongly supporting,
  1 partially relevant.

## Regenerating

The generator is `scripts/prepare-public-wiki.mjs` (Node >= 22, no
dependencies). Topic titles and revision ids are pinned in its article table.
Run from `nqt-next-rust/`:

```sh
node scripts/prepare-public-wiki.mjs                # fetch pinned revisions, regenerate
node scripts/prepare-public-wiki.mjs --validate     # offline consistency check
node scripts/prepare-public-wiki.mjs --out <dir>    # write to a different directory
```

Regeneration re-fetches only the pinned revisions; committed data is used for
evaluation.

## License and attribution

Corpus text comes from Wikipedia articles under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). See
`manifest.json` for the per-file source URL and revision. Any redistribution
of the corpus must carry the same license and attribution to Wikipedia.
