# Run semantic-search-http as a macOS launchd service

Use this setup when you want `semantic-search-http` running continuously so every Claude Code session (and any REST client) shares one warm process instead of spawning its own.

## Why use a launchd service?

`semantic-search-http` is intended to run continuously. Each stdio MCP client otherwise loads its own copy of torch + sentence-transformers (~400 MB–1 GB RSS). A launchd user agent gives you:

- automatic startup after login
- automatic restart if the process exits
- one warm indexer shared by N Claude sessions + REST clients
- easier status and log inspection

## Prerequisites

Install the tool first. On macOS use CPU-only — Apple GPU (MPS) is still auto-detected via PyTorch's built-in MPS backend; "CPU-only" just strips the unused 5GB of CUDA (Linux/NVIDIA) binaries:

```bash
uv tool install --index https://download.pytorch.org/whl/cpu \
  git+https://github.com/bborbe/semantic-search
```

(CUDA install — `uv tool install git+https://github.com/bborbe/semantic-search` — only applies to Linux with a dedicated NVIDIA GPU, never macOS.)

Or upgrade an existing install:

```bash
uv tool upgrade semantic-search
```

Verify the binary exists and note the path:

```bash
command -v semantic-search-http
```

Typical locations:

- `~/.local/bin/semantic-search-http` (uv tool install)
- `/opt/homebrew/bin/semantic-search-http`

## 1. Create a launch agent

Create `~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>com.github.bborbe.semantic-search-http</string>
    <key>ProgramArguments</key>
    <array>
        <string>/Users/YOUR_USER/.local/bin/semantic-search-http</string>
        <string>--host</string>
        <string>127.0.0.1</string>
        <string>--port</string>
        <string>8321</string>
    </array>
    <key>EnvironmentVariables</key>
    <dict>
        <key>CONTENT_PATH</key>
        <string>/Users/YOUR_USER/Documents/Obsidian/Personal,/Users/YOUR_USER/Documents/Obsidian/Work</string>
        <key>LOG_LEVEL</key>
        <string>INFO</string>
        <key>LOG_FILE</key>
        <string>/Users/YOUR_USER/Library/Logs/semantic-search/http.log</string>
    </dict>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/tmp/semantic-search-http.log</string>
    <key>StandardErrorPath</key>
    <string>/tmp/semantic-search-http.log</string>
</dict>
</plist>
```

**Important:**

- Replace the binary path with the output of `command -v semantic-search-http`.
- **launchd does NOT expand `~`** — use absolute paths everywhere, including inside `CONTENT_PATH`.
- `CONTENT_PATH` is comma-separated (no spaces after commas).
- `LOG_FILE` (optional) sends logs to a size-rotated file (50 MB × 3 backups) instead of stderr, so an always-on service cannot grow its log without bound. `StandardOutPath` / `StandardErrorPath` then only catch output from before logging is configured.

Load and start the service:

```bash
launchctl load ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
```

## 2. Manage the service

Stop:

```bash
launchctl unload ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
```

Restart (stop + start):

```bash
launchctl unload ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
launchctl load ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
```

## 3. Verify the service is running

Check launchd status:

```bash
launchctl list | grep semantic-search-http
```

A running service shows `0` or `-` in the status column. A non-zero exit code indicates a problem.

Check the process:

```bash
ps -ef | grep semantic-search-http | grep -v grep
```

Check the HTTP endpoint:

```bash
curl http://127.0.0.1:8321/health
```

Expected response:

```json
{"status": "ok", "paths": ["/Users/YOUR_USER/Documents/Obsidian/Personal", "..."], "indexed_files": 1234}
```

Check logs:

```bash
tail -f /tmp/semantic-search-http.log
```

First run downloads the embedding model (~90 MB) and builds the index. Subsequent runs are near-instant.

## 4. Point Claude Code at the service

Edit `~/.claude/mcp-personal.json` (or any mcp config) so Claude Code connects via HTTP instead of spawning its own stdio server:

```json
{
  "mcpServers": {
    "semantic-search": {
      "type": "http",
      "url": "http://127.0.0.1:8321/mcp"
    }
  }
}
```

All Claude Code sessions now share the one warm indexer.

## 5. Upgrade flow

```bash
uv tool upgrade semantic-search
launchctl unload ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
launchctl load ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
```

## One instance, many scopes

Run **one** `semantic-search-http` instance and give each client its own view with a
scope, rather than one instance per content domain. A per-domain instance means a
per-domain index: five daemons over overlapping content measured 10.3 GB combined
`phys_footprint` on 2026-09-11, almost all of it duplicated index data. One daemon holds
one union index; the scope filter narrows it per client.

Scopes are declared in a scope map and selected with `?scope=<name>`. The map is named by
the `SEMANTIC_SCOPE_MAP` env var when that variable is set; when it is unset or empty, the
server reads `~/.config/semantic-search/config.yaml`. See
[design/per-vault-scoping.md](design/per-vault-scoping.md) for the contract, the five scope
names, and the fail-closed default.

MCP clients differ only by the scope in their URL:

```json
{
  "mcpServers": {
    "semantic-search": {
      "type": "http",
      "url": "http://127.0.0.1:8321/mcp?scope=personal"
    },
    "semantic-search-brogrammers": {
      "type": "http",
      "url": "http://127.0.0.1:8321/mcp?scope=brogrammers"
    }
  }
}
```

Two clients, two scopes, **one port and one index**.

### Adding a scope

Add a name and its ordered root list to the scope map — `scopes.yaml` in the repo when
`SEMANTIC_SCOPE_MAP` points at it, otherwise `~/.config/semantic-search/config.yaml` — then
restart the daemon: the scope map is read at startup. A scope name is a dictionary key,
never a filesystem path and never a shell fragment.

### If you genuinely need a second instance

The label-suffix pattern below still works, and each instance still needs its own
`Label`, `Port`, and `StandardOutPath`. **Each instance MUST bind a unique port** — TCP
ports cannot be shared, so if two plists try to bind 8321 only one wins and the other
restarts in a loop. But a second instance means a second full index, which is exactly
the cost the scope design exists to avoid: prefer a scope.

| Component | Default | With suffix `personal` |
|-----------|---------|------------------------|
| Plist file | `com.github.bborbe.semantic-search-http.plist` | `com.github.bborbe.semantic-search-http-personal.plist` |
| `Label` key | `com.github.bborbe.semantic-search-http` | `com.github.bborbe.semantic-search-http-personal` |
| Log path | `/tmp/semantic-search-http.log` | `/tmp/semantic-search-http-personal.log` |
| Port | `8321` | e.g. `8322` |
| MCP server name | `semantic-search` | `semantic-search-personal` |

Load each plist independently:

```bash
launchctl load ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http-personal.plist
launchctl load ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http-work.plist
```

Verify:

```bash
launchctl list | grep semantic-search-http
```

`/semantic-search:configure` handles the label suffix when you choose "Add another instance" in its pre-flight prompt.

## Troubleshooting

### Service keeps restarting (non-zero exit in `launchctl list`)

Check `/tmp/semantic-search-http.log`. Common causes:

- wrong binary path in plist
- missing or invalid `CONTENT_PATH` (directories must exist)
- port 8321 already in use (`lsof -i :8321`)

### Plist loaded but `curl` hangs

First run is downloading the model or building the index. Watch the log:

```bash
tail -f /tmp/semantic-search-http.log
```

Typical first-run time: 5–30 seconds depending on vault size.

### Port 8321 already in use

Either an existing REST server is running, or another process grabbed the port. Identify it:

```bash
lsof -i :8321
```

Change the port in the plist (`--port 8322`) and update your Claude Code `url` to match.

### Claude Code says "MCP connection failed"

- Verify the service responds: `curl http://127.0.0.1:8321/mcp -X POST -H 'Content-Type: application/json' -d '{"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}'`
- Confirm the `url` in `mcp-personal.json` ends with `/mcp` (not just `/`)
- Restart Claude Code after editing the MCP config

### Changed `CONTENT_PATH` but service still indexes old paths

Restart the service after any `EnvironmentVariables` edit (launchd only reads the plist on load):

```bash
launchctl unload ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
launchctl load ~/Library/LaunchAgents/com.github.bborbe.semantic-search-http.plist
```

## Related

- `README.md` — overview and binaries
- `docs/systemd-user-service.md` — Linux equivalent
- `semantic-search-http --help` — CLI flags
