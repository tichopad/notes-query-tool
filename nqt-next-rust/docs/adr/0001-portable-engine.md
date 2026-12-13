# Keep the retrieval engine independent of the CLI

Desktop commands need cold startup while agents benefit from reusing an initialized engine. Both use the same public indexing and query operations. Separate portable logic from local storage and inference, and keep directory traversal and model downloads in the host so future consumers can supply text and model assets without a desktop filesystem.

Use four Cargo crates to enforce these boundaries. Prefer a small embedding interface over a general plugin system; introduce other platform adapters only when needed.
