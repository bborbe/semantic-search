"""Compare the Python and the Rust stdio MCP server.

Usage: python3 scripts/rust-stdio-parity.py NOTES_FOLDER QUERIES_FILE PYTHON_SERVER RUST_SERVER
"""

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

TOLERANCE = 0.0001


def answers(tool: str, notes: str, messages: list[Any]) -> tuple[list[Any], list[str], int]:
    """Send every message; return the answers, other stdout lines and the exit code."""
    home = tempfile.mkdtemp(prefix="rust-stdio-parity-")
    hub = os.environ.get("HF_HOME", str(Path.home() / ".cache/huggingface"))
    env = os.environ | {
        "HOME": home, "HF_HOME": hub, "HF_HUB_OFFLINE": "1", "CONTENT_PATH": notes,
    }  # fmt: skip
    process = subprocess.Popen(
        [tool, "serve"], env=env, text=True,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )  # fmt: skip
    assert process.stdin and process.stdout
    got, noise = [], []
    for message in messages:
        process.stdin.write(json.dumps({"jsonrpc": "2.0"} | message) + "\n")
        process.stdin.flush()
        while "id" in message:
            line = process.stdout.readline()
            if not line:
                raise SystemExit(f"{tool} stopped")
            if line.startswith("{") and json.loads(line).get("id") == message["id"]:
                got.append(json.loads(line))
                break
            if not line.startswith("{"):
                noise.append(line)
    process.stdin.close()
    return got, noise, process.wait(60)


def normal(value: Any) -> Any:
    """Parse JSON inside strings and drop what identifies the server."""
    if isinstance(value, dict):
        ignored = {"_meta", "serverInfo", "capabilities"}
        return {k: normal(v) for k, v in value.items() if k not in ignored}
    if isinstance(value, list):
        return [normal(v) for v in value]
    if isinstance(value, str) and value[:1] in ("[", "{"):
        try:
            return normal(json.loads(value))
        except ValueError:
            return value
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


def main() -> int:
    """Run all cases on both servers; exit 1 when an answer differs."""
    notes, queries_file, python, rust = sys.argv[1:5]
    note = str(sorted(Path(notes).glob("*.md"))[0])
    queries = [x for x in Path(queries_file).read_text().splitlines() if x.strip()]
    hello = {"protocolVersion": "2025-06-18", "capabilities": {}}
    hello["clientInfo"] = {"name": "parity", "version": "1"}
    calls: list[tuple[str, Any]] = [("search_related", {"query": x}) for x in queries]
    calls += [
        ("search_related", {"query": "goal", "top_k": 2}),
        ("search_related", {}),
        ("search_related", {"query": "goal", "top_k": "x"}),
        *(
            ("search_related", {"query": "goal", "top_k": x})
            for x in (3.0, 2.5, " 3 ", "3.0", None)
        ),
        *(
            ("get_content", {"path": note, "query": "goal", "context_lines": 0, "snippet": x})
            for x in (1, 0, 2, "yes", "Off", "maybe", None)
        ),
        ("check_duplicates", {"file_path": note}),
        ("check_duplicates", {"file_path": "nope.md"}),
        ("get_content", {"path": note}),
        ("get_content", {"path": note, "snippet": True, "query": "goal", "context_lines": 1}),
        ("get_content", {"path": "/etc/hosts"}),
        ("nope", {}),
    ]
    methods: list[tuple[str, Any]] = [("initialize", hello), ("tools/list", {})]
    methods += [("tools/call", {"name": n, "arguments": a}) for n, a in calls]
    messages: list[Any] = [{"id": i, "method": m, "params": p} for i, (m, p) in enumerate(methods)]
    messages.insert(1, {"method": "notifications/initialized"})
    (a, a_noise, a_code), (b, b_noise, b_code) = (
        answers(x, notes, messages) for x in (python, rust)
    )
    failed = 0
    for case, x, y in zip(methods, a, b, strict=True):
        refused = "result" in x and x["result"].get("isError")
        if refused and "validation error" in str(x) and y["result"].get("isError"):
            continue  # The wording for invalid arguments is allowed to differ.
        if not equal(normal(x), normal(y)):
            failed += 1
            print(f"DIFF {case}\n  python {str(x)[:900]}\n  rust   {str(y)[:900]}")
    print(f"cases={len(methods)} different={failed}")
    print(f"python: exit={a_code} other_lines={len(a_noise)}")
    print(f"rust:   exit={b_code} other_lines={len(b_noise)}")
    return int(failed > 0 or bool(b_noise) or b_code != 0)


if __name__ == "__main__":
    sys.exit(main())
