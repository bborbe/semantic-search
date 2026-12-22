"""Compare the Rust command line tool with the Python one on the same notes.

Both tools index the notes with the real model, each in its own new cache
folder, and must then print the same results and return the same exit codes.

Usage: python3 scripts/rust-parity.py NOTES_FOLDER QUERIES_FILE PYTHON_TOOL RUST_TOOL
"""

import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

SCORE_TOLERANCE = 0.0011  # the tools print three decimals


def run(tool: str, home: Path, notes: str | None, args: list[str]) -> tuple[int, list[str]]:
    """Run a tool with its own home folder; return exit code and stdout lines."""
    hub = os.environ.get("HF_HOME", str(Path.home() / ".cache/huggingface"))
    env = os.environ | {"HOME": str(home), "HF_HOME": hub, "HF_HUB_OFFLINE": "1"}
    env.pop("CONTENT_PATH", None)
    if notes is not None:
        env["CONTENT_PATH"] = notes
    done = subprocess.run([tool, *args], env=env, capture_output=True, text=True, check=False)
    return done.returncode, done.stdout.splitlines()


def same(left: list[str], right: list[str]) -> bool:
    """Compare result lines, allowing a rounding step in the scores."""
    if len(left) != len(right):
        return False
    for a, b in zip(left, right, strict=True):
        if a == b:
            continue
        a_score, _, a_path = a.partition("  ")
        b_score, _, b_path = b.partition("  ")
        if a_path != b_path or abs(float(a_score) - float(b_score)) > SCORE_TOLERANCE:
            return False
    return True


def main() -> int:
    """Run all cases; exit 1 when there is a difference."""
    notes, queries_file, python, rust = sys.argv[1:5]
    work = Path(tempfile.mkdtemp(prefix="rust-parity-"))
    homes = {python: work / "python", rust: work / "rust"}
    for tool, home in homes.items():
        home.mkdir()
        start = time.monotonic()
        code, _ = run(tool, home, notes, ["search", "warm up"])
        print(f"build rc={code} seconds={time.monotonic() - start:.1f} tool={tool}", flush=True)
        if code != 0:
            raise SystemExit("the index could not be built")

    queries = [q for q in Path(queries_file).read_text().splitlines() if q.strip()]
    files = sorted(str(p) for p in Path(notes).rglob("*.md"))
    if not files or not queries:
        raise SystemExit("there are no notes or no queries to compare")
    sample = files[:: max(1, len(files) // 10)][:10]
    cases: list[tuple[str | None, list[str]]] = [
        *((notes, ["search", "-n", "10", *q.split()]) for q in queries),
        *((notes, ["duplicates", "-t", "0.6", f]) for f in sample),
        (notes, ["duplicates", "no-such-file.md"]),
        (notes, ["search"]),
        (notes, ["unknown"]),
        (notes, []),
        (None, ["search", "x"]),
    ]

    def check(case: tuple[str | None, list[str]]) -> bool:
        root, args = case
        (a_code, a), (b_code, b) = (run(t, h, root, args) for t, h in homes.items())
        if a_code == b_code and same(a, b):
            return True
        print(f"DIFF {args} rc={a_code}/{b_code}")
        for line in [f"  python {x}" for x in a[:12]] + [f"  rust   {x}" for x in b[:12]]:
            print(line)
        return False

    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(check, cases))
    print(f"cli_cases={len(results)} cli_diff={results.count(False)} work={work}")
    return int(False in results)


if __name__ == "__main__":
    sys.exit(main())
