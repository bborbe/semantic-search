# Behaviour

How `semantic-search` reads, embeds, searches and saves notes. The programs replaced a Python version (up to v0.26.0) and were checked against it on 82,942 notes without a difference; a few rules below look odd because existing notes, ignore files and clients rely on them.

- Three programs share one library: `semantic-search-http`, `semantic-search-mcp`, `semantic-search`.
- Platforms: macOS arm64 (GPU through Metal) and Linux (CPU). Metal and Accelerate are macOS-only dependencies, so Linux builds and tests need no Apple frameworks.

## Embedding

- Model `all-MiniLM-L6-v2` through `candle`, `tokenizers` 0.22 (not 1.0, whose API differs). Truncate to 256 tokens including special tokens, no padding for a single text, mean pooling over the attention mask, L2 normalisation, float32.
- One text per forward pass. Batching 32 texts gave hardly more speed on the GPU and four times the memory footprint.
- Model files come from the standard Hugging Face cache (`HF_HOME` respected). If they are cached, no network access happens. If not, they are downloaded once.
- `SEMANTIC_SEARCH_DEVICE` = `cpu` or `metal` overrides the device. Default: Metal on macOS when available, otherwise CPU.

## Text preparation

Parts are joined with `\n`, in this order:

1. File stem with `-` and `_` turned into spaces, 3 times.
2. Frontmatter `title`, 3 times, when truthy.
3. One line of tags and aliases, 2 times: frontmatter tags, then inline tags, lowercased and de-duplicated by first appearance; then aliases in original case, not de-duplicated.
4. First line that starts with `# ` after trimming, heading text trimmed, 2 times.
5. First 500 whitespace-separated words of the body, joined with single spaces.

Details that are easy to get wrong:

- Frontmatter exists only when the content starts with `---`. It ends at the next `---` found anywhere after offset 3, not only at a line start. Without an end marker the whole content is the body.
- The body is cut off from the frontmatter *before* the YAML is parsed, so invalid YAML still loses its frontmatter text and just yields no metadata.
- YAML follows PyYAML `safe_load` (YAML 1.1), and values are turned into text the way Python `str()` does it: `yes` becomes `True`, `1.10` becomes `1.1`, a null list item becomes `None`, a nested list becomes `['a', 'b']`.
- One value PyYAML cannot construct, such as the date `2026-02-31`, discards the metadata of the whole file.
- YAML that parses to something truthy other than a mapping is an error, so that file is not indexed.
- Falsy `title`, `tags` and `aliases` values (empty, `0`, `false`, null) are skipped.
- Inline tags match `(?<!\w)#([\w\-/]+)` with Python's Unicode `\w`.
- Files are read as UTF-8 and fall back to Latin-1. `\r\n` and `\r` become `\n`, as in Python text mode. This also applies to returned file content.

## Which files are indexed

- Every `*.md` below each root, in root order. Hidden directories are included in a full build. Directory symlinks are not followed. Paths containing `.semantic-search` are skipped.
- `.semanticignore` at each root: gitignore rules relative to that root, as the Python library `pathspec` reads them (`src/patterns.rs` lists where that differs from git). A bad pattern is skipped with a warning and the good ones still apply. The rules also apply when the root is a relative path or a symlink; up to v0.26.0 they did not.
- A file that cannot be indexed is logged and skipped; it never stops a build.

## Search

- Exact inner product over all live vectors. Results are sorted by score, highest first.
- A scope filter compares symlink-resolved paths. A scope never returns fewer than `top_k` results because out-of-scope files ranked higher.
- Duplicates: score strictly above the threshold, the file itself excluded by resolved path. A relative file is tried against each root in order.
- Content: the resolved path must be inside the allowed roots. That check runs before the existence check. A snippet is centred on the line that contains the most words of the query, or shows the first lines when none matches.

## Index cache

- `<user cache>/semantic-search/<first 8 hex of md5 of the comma-joined resolved roots>/rust/index.bin`. Files of the Python version next to that folder are left alone.
- Vectors and paths go in one file with a magic number, format version, model name, dimension and checksum. It is written to a temporary file in the same directory and renamed.
- A damaged, truncated or foreign file is logged, discarded and rebuilt.
- Incremental changes save at most once every 2 hours, and on clean shutdown (SIGTERM and SIGINT).
- After loading, files changed since the last save, new files and vanished files are reconciled, and saved once at the end. The modification time of the index file is the time up to which every change is known to be in it, not the time of the save.

## Servers

- `/duplicates?threshold=` applies to that request; the MCP tool always uses 0.85.
- The scope of an MCP call is read from the URL of each request.
- A note below two nested roots appears once in results.
- The stdio server loads the model and the index on the first tool call, so it starts at once.
- Bad arguments of a tool call are tool errors (`isError`) with a short sentence.
- Frontmatter nested deeper than 100 levels, or with aliases that repeat more than 100,000 values, counts as invalid: the note is indexed without metadata.
- Logs never go to stdout. The scenarios look for the line `Manual reindex requested` and the routes listed at startup.
- `--version` prints the top version of `CHANGELOG.md` at build time, with `+unreleased` added while the top entry is `## Unreleased`.
