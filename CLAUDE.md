# CLAUDE.md

Semantic search over markdown files — MCP + REST modes.

## Release Checklist

**Before `dark-factory prompt approve`**: run `make scenarios`, which walks `scenarios/` against the working tree.

`autoRelease` is **off** for this repo — `.dark-factory.yaml` sets no `autoRelease` key, and `dark-factory config` resolves it to `false`. Verified 2026-08-17; check with `dark-factory config | grep autoRelease` rather than trusting this line. Consequences, traced through the dark-factory source:

- A completed prompt calls `CommitOnly` (`pkg/processor/workflow_helpers.go`) — it commits **locally** and logs `committed changes (autoRelease disabled, skipping tag)`.
- The branch is **not pushed**: the push is gated on `AutoRelease` (`pkg/processor/workflow_executor_direct.go`).
- No tag is cut and `## Unreleased` is **not** renamed. Releasing is a manual step — see [docs/releasing-semantic-search.md](docs/releasing-semantic-search.md).

**But a second, separate flag does release:** `.maintainer.yaml` sets `release.autoRelease: true`, so once a commit with `## Unreleased` bullets reaches `master`, the maintainer-watcher bot tags and releases it automatically. The real checkpoint is therefore **push**, not approve — approving ships nothing, pushing ships everything. Walk the gate before approving anyway, since approve → push is the path of least resistance.

Skip the scenario gate only if nothing in `src/`, `build.rs`, `Cargo.toml` or `Cargo.lock` changed. See [docs/releasing-semantic-search.md](docs/releasing-semantic-search.md) for the full flow.

## Dark Factory Workflow

**Never code directly.** All code changes go through the dark-factory pipeline.

### Complete Flow

**Spec-based (multi-prompt features):**

1. Create spec -> `/dark-factory:create-spec`
2. Audit spec -> `/dark-factory:audit-spec`
3. Approve the spec -> `dark-factory spec approve <name>`
4. dark-factory auto-generates prompts from spec
5. Audit prompts -> `/dark-factory:audit-prompt`
6. Approve the prompt -> `dark-factory prompt approve <name>`
7. Start daemon -> `dark-factory daemon` (use Bash `run_in_background: true`)
8. dark-factory executes prompts automatically

**Standalone prompts (simple changes):**

1. Create prompt -> `/dark-factory:create-prompt`
2. Audit prompt -> `/dark-factory:audit-prompt`
3. Approve the prompt -> `dark-factory prompt approve <name>`
4. Start daemon -> `dark-factory daemon` (use Bash `run_in_background: true`)
5. dark-factory executes prompt automatically

### Assess the change size

| Change | Action |
|--------|--------|
| Simple fix, config change, 1-2 files | Write a prompt -> `/dark-factory:create-prompt` |
| Multi-prompt feature, unclear edges, shared interfaces | Write a spec first -> `/dark-factory:create-spec` |

### Read the relevant guide before starting -- every time, not from memory

- Writing a spec -> read [[Dark Factory - Write Spec]] and [[Dark Factory Guide#Specs What Makes a Good Spec]]
- Writing prompts -> read [[Dark Factory - Write Prompts]] and [[Dark Factory Guide#Prompts What Makes a Good Prompt]]
- Running prompts -> read [[Dark Factory - Run Prompt]]

### Claude Code Commands

| Command | Purpose |
|---------|---------|
| `/dark-factory:create-spec` | Create a spec file interactively |
| `/dark-factory:create-prompt` | Create a prompt file from spec or task description |
| `/dark-factory:audit-spec` | Audit spec against preflight checklist |
| `/dark-factory:audit-prompt` | Audit prompt against Definition of Done |

### CLI Commands

| Command | Purpose |
|---------|---------|
| `dark-factory spec approve <name>` | Approve spec (inbox -> queue, triggers prompt generation) |
| `dark-factory prompt approve <name>` | Approve prompt (inbox -> queue) |
| `dark-factory daemon` | Start daemon (watches queue, executes prompts) |
| `dark-factory run` | One-shot mode (process all queued, then exit) |
| `dark-factory status` | Show combined status of prompts and specs |
| `dark-factory prompt list` | List all prompts with status |
| `dark-factory spec list` | List all specs with status |
| `dark-factory prompt retry` | Re-queue failed prompts for retry |
| `dark-factory prompt cancel <name>` | Cancel a running or queued prompt (never use `docker kill`) |

### Key rules

- Prompts go to **`prompts/`** (inbox) -- never to `prompts/in-progress/` or `prompts/completed/`
- Specs go to **`specs/`** (inbox) -- never to `specs/in-progress/` or `specs/completed/`
- Never number filenames -- dark-factory assigns numbers on approve
- Never manually edit frontmatter status -- use CLI commands above
- Always audit before approving (`/dark-factory:audit-prompt`, `/dark-factory:audit-spec`)
- Run `dark-factory prompt approve` / `dark-factory spec approve` yourself once the prompt/spec passed its auditor, and the daemon under the daemon-hygiene rule (`dark-factory status` first; background; log outside the repo; kill when idle). Global rule: `execution-phase-no-reask`.
- **Before starting daemon** -- run `dark-factory status` first to check if one is already running.
- **Start daemon in background** -- use Bash tool with `run_in_background: true` (not foreground, not detached with `&`)

**dark-factory runs in an image with Rust**, because its default image has no `cargo`. `.dark-factory.yaml` names it; it is not published, so build it once per computer, and again when `Dockerfile.dark-factory` changes:

```bash
docker build -t local/claude-yolo-rust:v0.18.1 - < Dockerfile.dark-factory
```

## Development Standards

### Toolchain

- Rust (stable), one crate at the top of the repo, three programs in `src/bin/`
- Clippy without warnings, `cargo fmt`

### Build and test

- `make precommit` — format + lint + tests
- `make test` — tests only
- `make scenarios` — release build, then the scenarios with the real model

### Test conventions

- Unit tests sit next to the code in `src/`
- `tests/server.rs` starts the real programs and checks what clients see
- Tests use `FakeEmbedder` (feature `fake-embedder`, environment variable `SEMANTIC_SEARCH_FAKE`), so they need no model and no network

## Architecture

```
src/
├── bin/          — the three programs
├── http.rs       — REST endpoints, /mcp, startup and shutdown
├── mcp.rs        — the MCP tools, shared by HTTP and stdio
├── cli.rs        — one-shot commands
├── service.rs    — loads the index in the background and holds it
├── index.rs      — build, update, save, reconcile, search
├── vectors.rs    — the vector table and its file format
├── watch.rs      — follows file changes
├── embed.rs      — the embedding model (candle; Metal on macOS)
├── text.rs       — from a note to the text that is embedded
├── pyyaml.rs     — frontmatter values, printed the way Python does
├── files.rs      — which files belong to a root
├── patterns.rs   — the pattern language of .semanticignore
├── scopes.rs     — the scope map
└── logging.rs    — log level, rotated log file
```

## Key Design Decisions

`docs/design/behaviour.md` has the details.

- **Weighted embeddings** — filename 3x, title 3x, tags 2x, H1 2x, body 1x (see `docs/design/weighted-embedding-strategy.md`). Changing the prepared text changes every vector, so it needs a rebuild of every index.
- **Exact search** — one dense table and a full scan; removed rows are replaced at once, so there is nothing to compact.
- **One change lock** — updates, table swaps and saves take the same lock, first. Searches never wait for a save.
- **The index file's modification time is a promise** — every change up to it is in the file. Startup re-reads what is newer, so a crash loses nothing.
- **Index in the user cache folder**, not in the vault.
