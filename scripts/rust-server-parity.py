"""Run the Python and the Rust HTTP server side by side and compare them.

Both servers get the same copy of the notes, new cache folders and spare
ports. Nothing outside a new temporary folder is written, and the live service
is never contacted.

Usage: python3 scripts/rust-server-parity.py NOTES_FOLDER QUERIES_FILE PYTHON_SERVER RUST_SERVER
"""

import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

TOLERANCE = 0.0001
MCP_HEADERS = {
    "Content-Type": "application/json",
    "Accept": "application/json, text/event-stream",
}


class Server:
    """One running server."""

    def __init__(self, name: str, tool: str, work: Path, notes: Path) -> None:
        """Start the server with its own home folder on a free port."""
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.port = probe.getsockname()[1]
        self.name, self.notes = name, notes
        self.command = [tool, "--port", str(self.port)]
        home = work / f"home-{name}"
        home.mkdir()
        hub = os.environ.get("HF_HOME", str(Path.home() / ".cache/huggingface"))
        self.env = os.environ | {
            "HOME": str(home), "HF_HOME": hub, "HF_HUB_OFFLINE": "1",
            "SEMANTIC_SCOPE_MAP": str(work / f"scopes-{name}.yaml"),
        }  # fmt: skip
        self.log = (work / f"{name}.log").open("w")
        self.home = home
        self.sessions: dict[str, str] = {}
        self.start()

    def start(self) -> None:
        """Start the process and wait for its port."""
        self.sessions.clear()
        self.process = subprocess.Popen(
            self.command, env=self.env, stdout=self.log, stderr=self.log
        )
        for _ in range(1200):
            try:
                self.http("/health")
                return
            except OSError:
                time.sleep(0.1)
        raise SystemExit(f"{self.name} does not answer")

    def http(self, path: str, method: str = "GET", body: Any = None, headers: Any = None) -> Any:
        """Send a request; return status, headers and text."""
        data = None if body is None else json.dumps(body).encode()
        url = f"http://127.0.0.1:{self.port}{path}"
        request = urllib.request.Request(url, data=data, headers=headers or {}, method=method)
        try:
            response = urllib.request.urlopen(request, timeout=300)
        except urllib.error.HTTPError as e:
            response = e
        return response.status, response.headers, response.read().decode()

    def rpc(self, scope: str, method: str, params: Any) -> Any:
        """Call an MCP method, opening a session for the scope first."""
        url = f"/mcp?{scope}"

        def send(message: Any) -> Any:
            session = self.sessions.get(scope)
            headers = MCP_HEADERS | ({"Mcp-Session-Id": session} if session else {})
            _, got, text = self.http(url, "POST", {"jsonrpc": "2.0"} | message, headers)
            data = [x[5:].strip() for x in text.splitlines() if x.startswith("data:")]
            return got, next((json.loads(x) for x in reversed(data) if x), text)

        if scope not in self.sessions:
            hello = {"protocolVersion": "2025-06-18", "capabilities": {}}
            hello["clientInfo"] = {"name": "parity", "version": "1"}
            got, _ = send({"id": 0, "method": "initialize", "params": hello})
            self.sessions[scope] = got["mcp-session-id"]
            send({"method": "notifications/initialized", "params": {}})
        return send({"id": 1, "method": method, "params": params})[1]

    def wait_ready(self) -> float:
        """Wait for the index; return the seconds it took."""
        start = time.monotonic()
        while not json.loads(self.http("/health")[2])["ready"]:
            time.sleep(0.2)
        return time.monotonic() - start

    def has(self, words: str, name: str, top_k: int = 1) -> bool:
        """Whether a note is among the best hits for some words."""
        query = urllib.parse.urlencode({"q": words, "scope": "all", "top_k": top_k})
        results = json.loads(self.http(f"/search?{query}")[2])["results"]
        return any(result["path"].endswith(name) for result in results)

    def saved(self, name: str) -> bool:
        """Whether a saved index file lists a note."""
        files = [p for p in self.home.rglob("semantic-search/**/*") if p.is_file()]
        return any(name.encode() in p.read_bytes() for p in files)


def normal(value: Any, server: Server) -> Any:
    """Remove what may differ: folder names, key order and small score steps."""
    if isinstance(value, dict):
        ignored = {"_meta", "serverInfo", "capabilities"}
        return {k: normal(v, server) for k, v in sorted(value.items()) if k not in ignored}
    if isinstance(value, list):
        return [normal(v, server) for v in value]
    if isinstance(value, str):
        try:
            inner = json.loads(value) if value[:1] in "[{" else None
        except ValueError:
            inner = None
        if inner is not None:
            return normal(inner, server)
        return value.replace(str(server.notes.parent), "BASE")
    return value


def equal(a: Any, b: Any) -> bool:
    """Deep comparison with a tolerance for scores."""
    if isinstance(a, float) and isinstance(b, float):
        return abs(a - b) <= TOLERANCE
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(equal(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(equal(x, y) for x, y in zip(a, b, strict=True))
    return bool(a == b)


def http_cases(queries: list[str], notes: list[str]) -> list[tuple[str, str]]:
    """Method and path of every REST case; ROOT stands for the notes folder."""
    q = urllib.parse.quote
    cases = [f"/search?q={q(x)}&scope={s}&top_k=10" for x in queries for s in ("all", "small")]
    cases += [f"/duplicates?file=ROOT/{q(n)}&threshold=0.6&scope=all" for n in notes]
    cases += [f"/content?path=ROOT/{q(n)}&scope=all" for n in notes[:4]]
    n = f"ROOT/{q(notes[0])}"
    cases += [
        "/health", "/health?scope=zz", "/nope", "/health/", "/mcp", "/mcp?scope=zz", "/mcp?scope=",
        "/search", "/search?q=", "/search?q=a", "/search?q=a&scope=", "/search?q=a&scope=zz",
        "/search?q=a&scope=all&scope=zz", "/search?q=a&scope=small&scope=all",
        "/search?q=a+b&scope=all",
        "/search?q=a&q=kafka&scope=all", "/search?q=a&scope=all,small",
        "/search?q=a&scope=all&top_k=9999",
        "/search?q=a&scope=all&top_k=x", "/search?q=a&scope=all&top_k=0",
        "/duplicates", "/duplicates?file=x.md", "/duplicates?file=x.md&scope=all",
        f"/duplicates?file={q(notes[1])}&scope=small&threshold=0.3",
        f"/duplicates?file={n}&scope=all&threshold=x",
        "/content?scope=all", f"/content?path={n}", "/content?path=/etc/hosts&scope=all",
        "/content?path=ROOT/../secret.md&scope=all", "/content?path=ROOT/no.md&scope=all",
        f"/content?path={n}&scope=small", f"/content?path={n}&scope=all&context_lines=x",
        f"/content?path={n}&scope=all&snippet=true&query=goal&context_lines=2",
        f"/content?path={n}&scope=all&snippet=TRUE&context_lines=1",
        f"/content?path={n}&scope=all&snippet=true&query=zzzzz&context_lines=-3",
    ]  # fmt: skip
    return [("GET", c) for c in cases] + [("POST", "/search?q=a&scope=all"), ("POST", "/reindex")]


def mcp_cases(queries: list[str], notes: list[str]) -> list[tuple[str, str, Any]]:
    """Scope, method and parameters of every MCP case."""

    def call(name: str, **arguments: Any) -> tuple[str, Any]:
        return "tools/call", {"name": name, "arguments": arguments}

    n = f"ROOT/{notes[0]}"
    cases = [
        ("tools/list", {}),
        *(call("search_related", query=x) for x in queries),
        call("search_related", query="a", top_k=2),
        call("check_duplicates", file_path=n),
        call("check_duplicates", file_path="nope.md"),
        call("get_content", path=n),
        call("get_content", path=n, snippet=True, query="goal", context_lines=1),
        call("get_content", path=n, snippet=True, query=None),
        call("get_content", path="/etc/hosts"),
        call("get_content", path="ROOT/no.md"),
        call("nope"),
    ]
    return [(scope, m, p) for scope in ("scope=all", "scope=small") for m, p in cases]


def changes_are_followed(server: Server) -> dict[str, bool]:
    """Change files below a running server and see whether search notices."""

    def soon(check: Any) -> bool:
        for _ in range(60):
            if check():
                return True
            time.sleep(0.25)
        return False

    root, result = server.notes / "live", {}
    root.mkdir()
    note = root / "zebra.md"
    note.write_text("zebra stripes savanna")
    result["create"] = soon(lambda: server.has("zebra stripes savanna", "zebra.md"))
    note.write_text("submarine periscope torpedo")
    result["edit"] = soon(lambda: server.has("submarine periscope torpedo", "zebra.md"))
    note.rename(root / "boat.md")
    result["rename"] = soon(lambda: server.has("submarine periscope torpedo", "boat.md"))
    (root / "new.tmp").write_text("volcano lava eruption")
    (root / "new.tmp").replace(root / "boat.md")
    result["replace"] = soon(lambda: server.has("volcano lava eruption", "boat.md"))
    (root / "boat.md").unlink()
    result["delete"] = soon(lambda: not server.has("volcano lava eruption", "boat.md"))
    folder = root / "before"
    folder.mkdir()
    (folder / "inner.md").write_text("lighthouse beacon keeper")
    soon(lambda: server.has("lighthouse beacon keeper", "before/inner.md"))
    folder.rename(root / "after")
    moved = soon(lambda: server.has("lighthouse beacon keeper", "after/inner.md"))
    result["move_folder"] = moved
    outside = server.notes.parent / "outside"
    outside.mkdir()
    (outside / "guest.md").write_text("tornado cyclone whirlwind")
    outside.rename(root / "outside")
    moved = soon(lambda: server.has("tornado cyclone whirlwind", "outside/guest.md"))
    result["move_folder_in"] = moved
    (root / "outside").rename(outside)
    result["move_folder_out"] = soon(
        lambda: not server.has("tornado cyclone whirlwind", "outside/guest.md")
    )
    (server.notes / ".semanticignore").write_text("live/hidden*\n")
    time.sleep(3)
    (root / "hidden.md").write_text("glacier crevasse icefall")
    (root / "shown.md").write_text("glacier crevasse icefall")
    shown = soon(lambda: server.has("glacier crevasse icefall", "shown.md"))
    result["ignore"] = shown and not server.has("glacier crevasse icefall", "hidden.md", 5)
    return result


def survives_restart(server: Server) -> dict[str, bool]:
    """Stop with SIGTERM right after a change; the change must be kept."""
    (server.notes / "live/late.md").write_text("pyramid pharaoh sphinx")
    time.sleep(5)
    start = time.monotonic()
    server.process.send_signal(signal.SIGTERM)
    code = server.process.wait(60)
    saved = server.saved("late.md")
    took = time.monotonic() - start
    server.start()
    server.wait_ready()
    kept = server.has("pyramid pharaoh sphinx", "late.md")
    return {"exit_0": code == 0, "within_5s": took < 5, "saved": saved, "kept": kept}


def main() -> int:
    """Run all comparisons; exit 1 when anything differs."""
    source, queries_file, python, rust = sys.argv[1:5]
    work = Path(tempfile.mkdtemp(prefix="rust-server-parity-")).resolve()
    servers = []
    for name, tool in (("python", python), ("rust", rust)):
        notes = work / name / "vault"
        shutil.copytree(source, notes)
        # Beside the vault: Python lists the notes of nested folders twice.
        small = work / name / "small"
        small.mkdir()
        (work / name / "secret.md").write_text("secret")
        for path in sorted(notes.glob("*.md"))[::20]:
            shutil.copy(path, small / f"copy of {path.name}")
        scopes = f"scopes:\n  all:\n    - {notes}\n  small:\n    - {small}\n"
        (work / f"scopes-{name}.yaml").write_text(scopes)
        servers.append(Server(name, tool, work, notes))
    failed = 0
    try:
        early = [s.http("/search?q=a&scope=all")[0::2] for s in servers]
        print(f"while indexing: {early[0]} / {early[1]}")
        failed += early[0] != early[1]
        for s in servers:
            print(f"{s.name}: ready after {s.wait_ready():.1f}s", flush=True)

        queries = [x for x in Path(queries_file).read_text().splitlines() if x.strip()]
        names = [p.name for p in sorted(Path(source).glob("*.md"))][::60][:8]
        rest, tools = http_cases(queries, names), mcp_cases(queries, names)
        answers: list[list[Any]] = []
        for s in servers:
            mine: list[Any] = []
            # MCP first: in Python a REST threshold changes later MCP answers.
            for scope, method, params in tools:
                real = json.loads(json.dumps(params).replace("ROOT", str(s.notes)))
                mine.append(normal(s.rpc(scope, method, real), s))
            for method, path in rest:
                status, _, text = s.http(path.replace("ROOT", str(s.notes)), method)
                # The wording of internal errors is allowed to differ.
                body = "error" if status == 500 else normal(text, s)
                mine.append([status, body])
            answers.append(mine)
        for case, a, b in zip([*tools, *rest], *answers, strict=True):
            if not equal(a, b):
                failed += 1
                print(f"DIFF {case}\n  python {str(a)[:600]}\n  rust   {str(b)[:600]}")
        print(f"http_cases={len(rest)} mcp_cases={len(tools)} different={failed}", flush=True)

        for s in servers:
            for check in (changes_are_followed, survives_restart):
                result = check(s)
                print(f"{s.name} {check.__name__}: {result}", flush=True)
                if s.name == "rust":
                    failed += list(result.values()).count(False)
    finally:
        for s in servers:
            s.process.kill()
    print(f"failed={failed} work={work}")
    return int(failed > 0)


if __name__ == "__main__":
    sys.exit(main())
