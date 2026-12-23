# Changelog

All notable changes to this project will be documented in this file.

Please choose versions by [Semantic Versioning](http://semver.org/).

* MAJOR version when you make incompatible API changes,
* MINOR version when you add functionality in a backwards-compatible manner, and
* PATCH version when you make backwards-compatible bug fixes.

## Unreleased

- docs: name the new code and vault folders in docs and scenarios

## v0.28.0

- fix: `scopes.yaml` and the configure command name `~/code` and `~/vaults`, where the repos and vaults now live

## v0.27.0

- feat: replace the Python version with the Rust version, which was in `rust/` and is now the whole project. Commands, endpoints, MCP tools and configuration stay the same. `uv tool install` and `uvx` no longer work after v0.26.0; use `brew install bborbe/tap/semantic-search` (Apple silicon) or `cargo install`
- feat: `/semantic-search:configure` installs with Homebrew or cargo, and recognises an old Python install
- fix: apply `.semanticignore` also below a folder that is configured as a relative path (such as the default `./content`) or through a symlink; its rules had no effect there. Call `/reindex` once to drop files that are already in such an index
- test: start the real programs in `tests/server.rs` and check REST, MCP, file changes and shutdown

## v0.26.0

- feat: add a Rust port of the CLI, the HTTP server and the stdio MCP server in `rust/` as a preview; the Python version stays the default
- docs: describe the behaviour both versions share, and the allowed differences, in `docs/design/rust-port-contract.md`
- ci: lint and test the Rust port
- feat: publish the Rust port to Homebrew (`brew install bborbe/tap/semantic-search`, Apple silicon) when a GitHub Release is published

## v0.25.0

- fix: raise the index save interval to 2 h — a ~140 MB index saved every minute still wrote ~2 MB/s and tripped the macOS disk-write limit
- feat: reconcile a loaded index against the vault at startup (re-index files modified after the last save, drop deleted ones), so a crash between throttled saves loses nothing

## v0.24.0

- fix: throttle incremental index saves to at most one per 60 s (`MIN_SAVE_INTERVAL`), with deferred saves written by the watcher tick and on exit — previously every changed file rewrote the whole FAISS index, a multi-GB disk-write storm under vault churn
- feat: `LOG_FILE` env var writes logs to a size-rotated file (50 MB × 3); uvicorn logs propagate to the same handler

## v0.23.3

- chore: restate the do-not-merge contract in the gate workflow

## v0.23.2

- docs: Remove the dark-factory approval gate from this repo's `CLAUDE.md`. It contradicted the global `execution-phase-no-reask` carve-out and would have stopped every spec and prompt approval.
- docs: Name the daemon and inline what the global rule grants in the `CLAUDE.md` dark-factory bullet, so the replacement for the removed approval gate is resolvable from inside the repo.

## v0.23.1

- docs: re-anchor the acceptance oracle in `docs/design/per-vault-scoping.md` to the two-axis equivalence test that actually shipped — a dedicated server over the full scope map must reproduce the deployed server byte-for-byte on paths **and** scores, and a dedicated index over the scope's own roots must match on paths and ordering. Records why the frozen fixture is no longer the oracle (it was never stable — the five originals reproduce only 57/70 of their own recording — and a live `VaultWatcher` moves the corpus under it), why score equality cannot be asserted against a single-scope index (the process index is built over the union of all declared scope roots, so the same document embedded into an index of a different size returns 1–2 float32 ULPs apart), and the measured result: 70/70 byte-identical on axis 1, 70/70 identical on paths and ordering on axis 2.

## v0.23.0

- feat: resolve every `?scope=` value a request carries to the union of the named scopes' roots, so a repeated-scope URL (for example `/search?q=alpha&scope=personal&scope=work`) answers from both scopes on `/search`, `/duplicates`, `/content` and the MCP mount alike. A single-scope request returns byte-identical results, a request naming an undeclared scope still fails closed with HTTP 400 `UNKNOWN_SCOPE`, and the offending name is named in a warning log line rather than the frozen response body.
- test: sweep fourteen queries through a repeated-scope request over a three-root corpus in `tests/test_union_scope_sweep.py`, asserting each query returns at least one path under every named scope and none outside them — including none from a declared third scope the request never names — plus that a repeated scope whose union matches nothing returns an empty result rather than an error.

## v0.22.1

- docs: record the eager-vs-lazy index-load decision and its measurement in the per-vault-scoping design doc — eager load settles at **1,555 MB** `phys_footprint` (peak **1,787 MB** across a full `/reindex`) against the five-instance **10.3 GB** baseline, so a lazy path would add per-scope loading, a second cache-key story and cold-request latency to save memory that is not scarce.

## v0.22.0

- feat: default the scope map to `~/.config/semantic-search/config.yaml`, so `semantic-search-http` starts with no `SEMANTIC_SCOPE_MAP` set — a package install now runs without any environment setup, and the launchd service no longer has to point its scope map at a path inside a git working tree. `SEMANTIC_SCOPE_MAP` still wins when set, the startup log names the resolved file and whether it came from the variable or the default, and a map that is missing, unreadable, or malformed still refuses to start with a non-zero exit.

## v0.21.0

- docs: state that the scope change is breaking as of v0.20.0 and add the single-`CONTENT_PATH` migration recipe — the server refuses to start without `SEMANTIC_SCOPE_MAP` and every REST and MCP request now needs `?scope=`, but the v0.20.0 entry is tagged `feat:` and carries no breaking marker, so a reader upgrading had no documented path back to a working setup.

## v0.20.1

- fix: assemble the embedding tag block in authored order instead of from a `set`, so an unchanged file produces the same embedding in every process — a document's tags are emitted frontmatter-first then inline, deduplicated with the first occurrence winning, and search rankings no longer drift between restarts and index rebuilds.
- docs: state the tag-ordering contract in the weighted-embedding design doc — the order of the tag block is a documented requirement rather than an implementation detail, because assembling it from an unordered collection makes the embedding, and therefore the search ranking, differ between processes that read the identical file.
- test: add a cross-process regression test that proves the tag block is seed-independent — three subprocesses started with three different `PYTHONHASHSEED` values must report three distinct pids and hash fingerprints, one identical tagged digest, one identical untagged control digest, and the authored tag order under every seed.

## v0.20.0

- feat: scope the read paths — `/search`, `/duplicates`, and `/content` now answer only from the requested scope's roots: a scoped search widens its retrieval window rather than returning fewer than `top_k` results when out-of-scope documents crowd the nearest-neighbour window, duplicate detection never returns an out-of-scope candidate, and an out-of-scope `/content` path is refused with the existing `PATH_OUTSIDE_ROOTS` error. Response envelopes are unchanged.
- feat: the HTTP server now requires a `scope` query parameter on `/search`, `/duplicates`, and `/content`, and refuses a request that names no scope or an unknown scope with HTTP 400 (`MISSING_SCOPE` / `UNKNOWN_SCOPE`) instead of answering it from the full index. The scope map lives in `scopes.yaml` and is named by the `SEMANTIC_SCOPE_MAP` environment variable.
- feat: scope the MCP-over-HTTP mount — a request to `/mcp` that names no scope or an unknown scope is refused with HTTP 400 (`MISSING_SCOPE` / `UNKNOWN_SCOPE`) by a pure ASGI middleware before the MCP protocol layer runs, and the `search_related`, `check_duplicates`, and `get_content` tools answer only from the scope bound when their MCP session was established. The scope travels as context-scoped state the HTTP layer binds, never anything stored on the shared indexer; the stdio transport is untouched and still answers from `CONTENT_PATH` with no scope handling.
- feat: MCP clients now select their view with a scope in the config URL (`http://127.0.0.1:8321/mcp?scope=personal`) instead of a per-vault port — one server and one index serve every scope. Existing per-vault MCP server **names** are unchanged; only the URL each name points at changes.
- feat: add `scripts/replay-scope-fixture.py`, a standard-library-only command that replays the frozen pre-consolidation acceptance baseline against a live scoped server scope by scope and compares each `/search` result's paths in order. It exits 0 on a full match, 1 naming the scope and query when a comparison differs, and 2 on a reason on stderr when comparison was impossible (unreadable or malformed fixture, unreachable server, timeout, non-2xx, or a response body outside the `{"query", "results", "count"}` envelope). The fixture is read-only — the tool never rewrites it.

## v0.19.0

- fix: route the /reindex endpoint through the compaction guard — a manual reindex can no longer run concurrently with an automatic compaction, and file changes made during a manual reindex are re-applied instead of being discarded by the post-rebuild swap.
- feat: /reindex returns HTTP 409 with error code REINDEX_IN_PROGRESS when a rebuild is already in flight, instead of starting a second one.

## v0.18.1

- fix: serialize index compaction — only one rebuild runs at a time, and requests arriving during an in-flight rebuild are skipped instead of starting their own. A high-churn vault previously drove the indexer into unbounded parallel rebuilds that saturated the GIL and never completed.
- fix: re-apply files added or removed during a compaction rebuild, so edits made while the index rebuilds are no longer discarded by the post-rebuild swap.
- fix: write the index cache atomically (temp file + rename) so an interrupted write can no longer leave a truncated index_meta.json behind.
- fix: rebuild the index instead of failing permanently when the on-disk cache is corrupt or unreadable — a damaged cache previously left the service stuck reporting ready=false.

## v0.18.0

- feat: add `VaultIgnore` module (`src/semantic_search/ignore.py`) — loads `.semanticignore` from vault root, compiles gitignore-style patterns via `pathspec`, and exposes `is_ignored(path)` predicate; oversized (>1 MiB) or unreadable files fall back to accept-all with ERROR log; malformed pattern lines (bad character ranges etc.) log ERROR with line number and are skipped while remaining patterns still apply; `.semanticignore` itself is always reported as ignored
- feat: wire `VaultIgnore` into `VaultIndexer` — `rebuild_index` and `add_file_to_index` now skip files matched by the owning vault's `.semanticignore`; per-vault skip count logged at INFO after each rebuild; each vault uses its own rules independently; missing `.semanticignore` means "index everything" (no behavior change for existing vaults)
- feat: wire `.semanticignore` ignore gate into file-watcher event handler — `on_created`/`on_modified` events for ignored paths are dropped before reaching `_pending`; `on_moved` destinations matching ignore patterns are also excluded; editing `.semanticignore` at runtime triggers an atomic per-vault reload so subsequent events use the new rules immediately

## v0.17.0

- feat: add `/semantic-search:explorer` command + `explorer-assistant` agent — goal-directed vault exploration via Planner/Generator/Evaluator loop with filesystem-shared state (`spec.md`/`notes/`/`visited.md`/`findings.md`/`synthesis.md`); planner interprets the question into sub-questions, generator picks one move per iteration (semantic search, vault read, wikilink follow, URL/repo fetch), evaluator decides covered/partial/open and returns CONTINUE/SATISFIED/INSUFFICIENT-NO-MORE-LEADS; stops on satisfied verdict, exhausted leads, hard-cap, or saturation guard

## v0.16.1

- docs: add CI and DeepWiki badges to README

## v0.16.0

- feat: add `--version` / `-V` to all three CLIs (`semantic-search`, `semantic-search-mcp`, `semantic-search-http`)

## v0.15.2

- chore: Lower `requires-python` floor from `>=3.14` to `>=3.13` and move ruff `target-version` / mypy `python_version` in lockstep. Unblocks installation in containers that ship only Python 3.13 (Debian 13 trixie default, Ubuntu 24.04 LTS after the 3.12 window). No source code change; `uv.lock` regenerated against the new floor.

## v0.15.1

- fix(indexer): `get_content` rejected valid paths whose vault root crossed a symlink (e.g. macOS `/tmp` → `/private/tmp`). The validator now resolves vault roots before the `is_relative_to` comparison.
- test: add regression `test_unresolved_vault_path_with_symlink_root_accepted`; align `/content` 503 test with `/search` pattern (patch `_build_indexer_in_background`).
- chore(scenarios): add `004-http-content-fetch-happy-path.md` and `005-http-content-fetch-error-responses.md` covering real-socket end-to-end coverage that `TestClient` cannot exercise.
- chore: bump plugin JSONs (`.claude-plugin/plugin.json`, `marketplace.json`) from 0.11.0 to 0.15.1 to align with the binary version (catches up on docs changes shipped since v0.11.0).

## v0.15.0

- feat: Add `get_content` MCP tool and `GET /content` REST endpoint for retrieving file content from indexed vaults. Supports full-file and query-focused snippet modes. Enables remote deployment of semantic-search clients without filesystem access to the vault directory.

## v0.14.0

- feat: add `get_content` MCP tool exposing `VaultIndexer.get_content()` to the MCP protocol layer

## v0.13.0

- feat: add `GET /content` REST endpoint exposing `VaultIndexer.get_content()` over HTTP

## v0.12.0

## v0.11.1

- fix: route logger output to stderr (was stdout, corrupted stdio MCP protocol channel during serve mode)

## v0.11.0

- feat: `/semantic-search:search` and `/semantic-search:research` now query every available semantic-search MCP instance and merge results by score. Add `--server=<label>` flag to scope to a single instance. Conventional labels (`personal`, `work`) listed in each command's `allowed-tools`; custom labels reach via REST fallback (port-scanning of running `semantic-search-http` services).
- chore: extract `check-versions` to `scripts/check-versions.sh` (4-field locked check: CHANGELOG top + `plugin.json` + `marketplace.json` `metadata.version` + `plugins[0].version`); add `make check-versions` and `make release-check` (`precommit + check-versions`). Aligns with `dark-factory` / `vault-cli` / `coding` release-gate shape.
- docs: add `docs/releasing-semantic-search.md` covering two-surface release model (Python pkg via `hatch-vcs` + plugin), version alignment, install gate, plugin release procedure.

## v0.10.5

- feat: Adopt `hatch-vcs` so the Python package version is derived from git tags. `pyproject.toml` no longer carries a manual `version` field — `git tag vX.Y.Z` is now the single source of truth. `__version__` reads from a generated `src/semantic_search/_version.py` (gitignored). No more drift between tag, package version, and what `uv tool list` reports.

## v0.10.4

- fix: Bump `pyproject.toml` version from `0.6.2` (stale since 2025-09) to `0.10.4`. The Python package version was never bumped despite v0.7–v0.10 releases, so `uv tool list` reported `v0.6.2` regardless of which commit was installed — breaking the v0.10.3 outdated-binary detection in `/semantic-search:configure`. Going forward, plugin and Python package share a single version train.

## v0.10.3

- feat: `/semantic-search:configure` now compares installed vs. latest version (`uv tool list` vs. GitHub releases API) and offers `uv tool upgrade semantic-search` when out of date. Includes restart hints for any running launchd/systemd instances so they pick up the new binary. Skips silently if the GitHub API is unreachable.

## v0.10.2

- feat: `/semantic-search:configure` auto-suggests `max(existing port) + 1` when adding a new instance, instead of starting at 8321 and prompting on conflict. Reconfigure path reuses the existing port by default.
- docs: Explicit "each instance MUST bind a unique port" note in the multi-instance sections of `docs/launchd-service.md` and `docs/systemd-user-service.md` — TCP can't be shared, so two plists/units on the same port cause one to restart in a loop.

## v0.10.1

- chore: Replace domain-specific examples with generic placeholders (`work`, `kubernetes deployment`, `project`) across docs, CLI help text, indexer comments, and tests. Repo is public — examples should be domain-neutral.

## v0.10.0

- feat: `/semantic-search:configure` now does pre-flight detection (probes `/health`, lists existing launchd/systemd units, reads existing MCP registration) and offers Skip / Add-another-instance / Reconfigure paths instead of blindly writing a new plist.
- feat: Multi-instance support — `/configure` accepts an instance label (e.g. `personal`, `work`) that becomes the plist/unit suffix and the MCP server name suffix, so multiple `semantic-search-http` services can run side-by-side on different ports for different content domains.
- docs: Added "Multi-instance setup" sections to `docs/launchd-service.md` and `docs/systemd-user-service.md` documenting the label/port/MCP-name pattern.

## v0.9.1

- feat: `/semantic-search:search` and `/semantic-search:research` now try the MCP tool first and fall back to the REST endpoint (`http://127.0.0.1:8321/search`) when MCP is unavailable. Useful before `/semantic-search:configure` registers MCP, or when MCP config is broken but the HTTP service is up. Override the URL with `SEMANTIC_SEARCH_URL`.

## v0.9.0

- feat: Package as Claude Code marketplace plugin. Adds `.claude-plugin/{plugin,marketplace}.json` and three commands: `/semantic-search:configure` (interactive launchd/systemd-user setup + MCP registration), `/semantic-search:search` (wraps `search_related`), `/semantic-search:research` (multi-step synthesis across results). Install via `claude plugin marketplace add bborbe/semantic-search && claude plugin install semantic-search`.

## v0.8.4

- fix: Implement `on_moved` in `_VaultEventHandler` so atomic-replace writes (Obsidian, obsidian-git) keep files in the index. Without this, every Obsidian save silently dropped the file from the index because the rename phase was unhandled.
- fix: Extract `_is_path_indexable` helper so the `.md` + dotfile-segment filter applies symmetrically to both source and destination paths in move events.

## v0.8.3

- fix: HTTP server test suite — prevent background indexer build from overwriting mocked state. `_build_indexer_in_background` now skips when `_indexer_ready` is already set, and the 503-not-ready test patches the build coroutine so the race that caused 7 test failures in CI is eliminated.
- chore: ignore `/.dark-factory.log`

## v0.8.2

- fix: Disable `tqdm` progress bar in `sentence-transformers` encode calls — eliminates `'tqdm' object has no attribute 'sp'` race condition that occurred when the watcher thread and HTTP search handler called `model.encode()` concurrently. 153 production errors pre-v0.8.1; residual risk during cold-start rebuild / tombstone compaction now eliminated.

## v0.8.1

- fix: HTTP server now binds its port immediately on startup and builds the initial vault index in a background task. `/health` returns `{"status":"indexing","ready":false,...}` during the build and `{"status":"ok","ready":true,...}` once done. `/search`, `/duplicates`, and `/reindex` return HTTP 503 with a `Retry-After: 5` header while the indexer is not yet ready. Fixes connection-refused / hung requests during cold start on large vaults.

## v0.8.0

- feat: Move persistent index cache from OS temp directory to platformdirs user cache dir (macOS: ~/Library/Caches/semantic-search/, Linux: ~/.cache/semantic-search/, Windows: %LOCALAPPDATA%/semantic-search/Cache/). macOS no longer auto-cleans the cache.
- feat: One-time best-effort migration of existing tempdir cache to the new user cache location on first startup — no forced re-embed for existing users.

## v0.7.1

- fix: Run blocking VaultIndexer.search and VaultIndexer.find_duplicates calls via starlette.concurrency.run_in_threadpool so HTTP endpoints no longer block the asyncio event loop. /health and /mcp now stay responsive while a search or duplicate query is in flight.

## v0.7.0

- feat: Rename package from semantic-search-mcp to semantic-search (binary, imports, package name)
- fix: Prevent unbounded memory growth in VaultIndexer — deduplicate index entries on file modify, remove content from metadata, debounce watcher events, and replace per-delete rebuild with batched rebuild
- feat: Add `semantic-search` CLI binary exposing only `search` and `duplicates` commands (no `serve`)
- fix: Convert file watcher from full index rebuild per event to true incremental add/update/remove, ending the runaway rebuild loop that re-embedded all ~4000 vault files on every save.
- fix: Filter watcher events to ignore non-markdown files and any path with a dotfile segment (.git, .obsidian, .semantic-search, .DS_Store). Eliminates self-triggered rebuilds caused by save_index writes.
- fix: Remove process-PID from FAISS index cache path so the embedded index survives process restart (startup now loads from disk instead of re-embedding).
- feat: Tombstone-based logical delete for indexed entries; search and find_duplicates filter tombstones; index self-compacts when tombstone ratio exceeds 20%.

## v0.6.2

- Fix fastmcp + pydantic >=2.12 compatibility by pinning fastmcp>=2.12.4
- Add import smoke tests to catch dependency incompatibilities
- Improve README install/upgrade documentation

## v0.6.1

- Add REST server mode for OpenClaw and HTTP clients
- New `--mode rest` option for serve command
- REST endpoints: /search, /duplicates, /health, /reindex
- Configurable port with `--port` flag (default: 8321)
- Index stays in memory with file watching (same as MCP mode)
- Improve README with uv tool install instructions and CPU-only note
- Add CI workflow for lint, typecheck, and tests

## v0.6.0

- Upgrade to Python 3.14 from 3.12
- Update major dependencies: anyio 4.12.1, cryptography 46.0.4, fastmcp 2.14.5, huggingface-hub 1.3.7, numpy 2.4.2
- Update development tools: mypy 1.19.1, ruff with enhanced rule set
- Add croniter dependency for scheduling support
- Improve type safety with stricter mypy configuration

## v0.5.1

- Fix tilde expansion in vault paths (CONTENT_PATH with ~/ now works correctly)
- Add test coverage for tilde path expansion

## v0.5.0

- Add inline tag extraction from markdown content (#tag syntax)
- Merge inline tags with frontmatter tags (lowercase, deduplicated)
- Add comprehensive test coverage for tag extraction edge cases
- Support special characters in tags (hyphens, underscores, slashes)
- Update documentation with indexed content details

## v0.4.1

- Extract factory function to dedicated factory.py module (composition root pattern)
- Add logging_setup.py for centralized logging configuration
- Add LOG_LEVEL environment variable support for runtime log control
- Add comprehensive CLI exception handling (FileNotFoundError, OSError, KeyboardInterrupt)
- Add proper exit codes for CLI errors (130 for Ctrl+C interruption)

## v0.4.0

- Migrate package to modern src/ layout (semantic_search_mcp/ → src/semantic_search_mcp/)
- Migrate build system from setuptools to hatchling
- Enable strict mypy mode with targeted type ignore overrides (global ignore → 2 packages)
- Add enhanced type annotations for watchdog (replace 4 Any types with proper types)
- Add thread safety to lazy-initialized globals in server.py
- Add pytest async configuration for fastmcp compatibility
- Add __version__ string to package __init__.py
- Improve type guard pattern in cli.py (replace assert with explicit check)
- Simplify Makefile (37 → 22 lines, remove verbose echo statements)
- Add comprehensive ruff rules (SIM, RUF)
- Add readme field to pyproject.toml
- Update mypy source path to src/ directory
- Add verbose output to pytest in Makefile

## v0.3.0

- Add comprehensive type hints throughout codebase
- Replace print() with proper logging (info/warning/error levels)
- Enable strict mypy type checking (disallow_untyped_defs)
- Add types-PyYAML dependency for YAML type stubs
- Add C4 (flake8-comprehensions) to ruff lint rules
- Add BSD-2-Clause license to pyproject.toml
- Add install target to Makefile
- Include typecheck in Makefile check target
- Rename index_file() to add_file_to_index() to avoid naming collision

## v0.2.1

- Add ruff linting and formatting to Makefile
- Fix lint errors (ambiguous variable names, strict zip)
- Improve pyproject.toml with ruff and mypy config

## v0.2.0

- Add multi-directory support via comma-separated CONTENT_PATH
- Add pytest test suite with 11 tests
- Add Makefile with test target

## v0.1.1

- Add authorization restrictions to GitHub Actions workflows
- Restrict @claude trigger to bborbe and trusted collaborators only

## v0.1.0

- Add semantic search over markdown files using sentence-transformers
- Add duplicate/similar note detection
- Add MCP server with `search_related` and `check_duplicates` tools
- Add auto-updating index with file watcher
- Store indexes in temp directory for multi-session isolation
