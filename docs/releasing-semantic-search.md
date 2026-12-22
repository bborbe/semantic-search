# Releasing Semantic Search

**Merging to `master` ships.** `.maintainer.yaml` sets `release.autoRelease: true`: once a commit with `## Unreleased` bullets reaches `master`, the release bot renames that section to `## vX.Y.Z`, tags the commit and publishes a GitHub Release. Publishing starts `.github/workflows/release.yml`, which builds the programs and updates the Homebrew cask. There is no further checkpoint after the merge, so everything below happens before it.

## Before the merge

1. `make precommit`: format, lint, unit tests, and `tests/server.rs`, which starts the real programs with a stand-in for the model.
2. `make scenarios`: walks `scenarios/001` to `006` with the release build and the real model. Skip this only if nothing in `src/`, `build.rs`, `Cargo.toml` or `Cargo.lock` changed.
3. Write the change under `## Unreleased` in `CHANGELOG.md`.
4. Set the version the release will get in all three plugin fields: `version` in `.claude-plugin/plugin.json`, and `metadata.version` and `plugins[0].version` in `.claude-plugin/marketplace.json`. The bot takes the next minor version for `feat:` bullets and the next patch version otherwise. It never edits these files.

The scenarios start their servers with a scope map of their own and a small set of notes, never with your real folders.

## Versions

The changelog, the tag, the programs and the plugin share one version. The programs take theirs from the top entry of `CHANGELOG.md` when they are built (`build.rs`); a build from a commit with an `## Unreleased` section reports the last release plus `+unreleased`. The release workflow refuses a commit whose top entry is not the released tag. `make check-versions` compares the changelog with the plugin fields; it fails between the merge and the release, and has to pass afterwards.

## After the merge

```bash
TAG=vX.Y.Z
gh release view "$TAG" -R bborbe/semantic-search --json assets --jq '.assets[].name'
gh run list -R bborbe/semantic-search --workflow=release.yml --limit 1   # success
brew update && brew upgrade bborbe/tap/semantic-search
semantic-search --version                                                # must equal $TAG
```

Then restart the service ([macOS](launchd-service.md), [Linux](systemd-user-service.md)). `brew upgrade` does not do that, and the old process keeps running until then.

## Homebrew

The workflow builds on macOS for Apple silicon, attaches the archive to the Release and pushes the cask `semantic-search` to `bborbe/homebrew-tap`, which needs the repository secret `HOMEBREW_TAP_TOKEN`. Repeat a failed run with `gh run rerun`. To try the build without publishing:

```bash
HOMEBREW_TAP_TOKEN=x goreleaser release --snapshot --clean
```

## Releasing by hand

Only needed when the bot is not available: rename `## Unreleased` to `## vX.Y.Z`, run `make release-check`, commit as `release vX.Y.Z`, tag, push both, and publish the Release:

```bash
TAG=vX.Y.Z
gh release create "$TAG" -R bborbe/semantic-search --title "$TAG" \
  --notes "$(awk -v tag="## $TAG" '$0 == tag {f=1; next} /^## v/ {f=0} f' CHANGELOG.md)"
```

## Things to keep stable

- **Scopes fail closed.** The server refuses to start without a readable scope map, and `/search`, `/duplicates`, `/content` and `/mcp` answer 400 `MISSING_SCOPE` or `UNKNOWN_SCOPE` otherwise. There is deliberately no default scope. See [design/per-vault-scoping.md](design/per-vault-scoping.md).
- **MCP server names.** `commands/search.md` and `commands/research.md` list `mcp__semantic-search__`, `mcp__semantic-search-personal__` and `mcp__semantic-search-work__` in `allowed-tools`; other names work through REST only.
- **Service names.** The REST fallback finds servers by the launchd label or systemd unit `com.github.bborbe.semantic-search-http[-<label>]` / `semantic-search-http[-<label>]`. `commands/configure.md` creates them.
- **The Python version.** It ended with v0.26.0. Its last source is at that tag.
