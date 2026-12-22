# Rust Port Contract

What the Rust binaries must reproduce from the Python service, and the few places they may differ. The Python source stays the reference until the switch; where this page and the Python code disagree, the Python code wins and this page gets fixed.

## Layout

- The Rust crate lives in `rust/` in this repo. Python stays untouched in `src/semantic_search/`.
- Three binaries with the same names and arguments as today: `semantic-search-http`, `semantic-search-mcp`, `semantic-search`.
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
- YAML that parses to something truthy other than a mapping makes the Python code raise, so that file is not indexed. The Rust port does the same.
- Falsy `title`, `tags` and `aliases` values (empty, `0`, `false`, null) are skipped.
- Inline tags match `(?<!\w)#([\w\-/]+)` with Python's Unicode `\w`.
- Files are read as UTF-8 and fall back to Latin-1. `\r\n` and `\r` become `\n`, as in Python text mode. This also applies to returned file content.

## Which files are indexed

- Every `*.md` below each root, in root order. Hidden directories are included in a full build. Directory symlinks are not followed. Paths containing `.semantic-search` are skipped.
- `.semanticignore` at each root: gitignore rules relative to that root, as the Python library `pathspec` reads them (`rust/src/patterns.rs` lists where that differs from git). A bad pattern is skipped with a warning and the good ones still apply.
- A file that cannot be indexed is logged and skipped; it never stops a build.

## Search

- Exact inner product over all live vectors. Results are sorted by score, highest first.
- A scope filter compares symlink-resolved paths. A scope never returns fewer than `top_k` results because out-of-scope files ranked higher.
- Duplicates: score strictly above the threshold, the file itself excluded by resolved path. A relative file is tried against each root in order.
- Content: the resolved path must be inside the allowed roots. That check runs before the existence check. Snippet rules as in `VaultIndexer.get_content`.

## Index cache

- Own files in a `rust/` subdirectory of the Python cache directory (`<user cache>/semantic-search/<first 8 hex of md5 of the comma-joined resolved roots>/`). The Python cache files are never read, changed or deleted, so rolling back needs no rebuild.
- Vectors and paths go in one file with a magic number, format version, model name, dimension and checksum. It is written to a temporary file in the same directory and renamed.
- A damaged, truncated or foreign file is logged, discarded and rebuilt.
- Incremental changes save at most once every 2 hours, and on clean shutdown (SIGTERM and SIGINT).
- After loading, files changed since the last save, new files and vanished files are reconciled, and saved once at the end.

## Allowed differences

| Area | Python | Rust |
|---|---|---|
| `/duplicates?threshold=` | changes the threshold for later MCP `check_duplicates` calls too (a bug) | applies to that request only; MCP always uses 0.85 |
| MCP scope | bound when the session is created | read from each request's URL; clients send the same URL every time |
| Text of HTTP 500 error messages | Python exception text | Rust error text; status code and JSON fields are the same |
| Compaction | dead vectors pile up and trigger a full rebuild | never needed; a removed vector is replaced at once |
| Overlapping roots | a file below two nested roots appears twice in results | appears once |
| Folder moved out of a root | its notes stay in the results until the next start | removed at once |
| stdio server | loads the model and index on the first tool call | the same |
| `--version` | version of the installed package | top version of `CHANGELOG.md` at build time; `+unreleased` is added while that is `## Unreleased` |
| Text of MCP answers to invalid arguments | Pydantic's validation text | a short sentence; both are tool errors (`isError`) |
| Extreme frontmatter | read, as long as memory and recursion allow | nesting beyond 100 levels, or aliases that repeat more than 100,000 values, count as invalid: the note is indexed without metadata |
| Log line wording | — | free, except `Manual reindex requested` and the routes at startup, which the scenarios look for; the same `LOG_LEVEL`, the same `LOG_FILE` rotation (50 MB, 3 backups) and no log output on stdout |
| Scores | — | within 0.0001 |
