"""Compare the search results of two running servers in every scope.

Both must serve the same unchanging notes and the same scope map. Only GET
requests are sent, one at a time.

Usage: python3 scripts/rust-scope-parity.py QUERIES_FILE PYTHON_URL RUST_URL SCOPE...
"""

import json
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

TOLERANCE = 0.0001


def search(base: str, query: str, scope: str) -> tuple[list[dict[str, Any]], float]:
    """Return the top 10 and the milliseconds the request took."""
    parameters = urllib.parse.urlencode({"q": query, "scope": scope, "top_k": 10})
    start = time.monotonic()
    with urllib.request.urlopen(f"{base}/search?{parameters}", timeout=300) as response:
        results = json.load(response)["results"]
    return results, (time.monotonic() - start) * 1000


def same(a: list[dict[str, Any]], b: list[dict[str, Any]]) -> bool:
    """Same notes with the same scores; notes with equal scores may swap."""
    if len(a) != len(b) or {x["path"] for x in a} != {x["path"] for x in b}:
        return False
    scores = {x["path"]: x["score"] for x in b}
    ordered = all(abs(x["score"] - y["score"]) <= TOLERANCE for x, y in zip(a, b, strict=True))
    return ordered and all(abs(x["score"] - scores[x["path"]]) <= TOLERANCE for x in a)


def main() -> int:
    """Print one line per scope; exit 1 when a query differs."""
    queries_file, python, rust, *scopes = sys.argv[1:]
    queries = [x for x in Path(queries_file).read_text().splitlines() if x.strip()]
    failed = 0
    for scope in scopes:
        different, times = 0, ([], [])
        for query in queries:
            (a, a_ms), (b, b_ms) = search(python, query, scope), search(rust, query, scope)
            times[0].append(a_ms)
            times[1].append(b_ms)
            if not same(a, b):
                different += 1
                print(f"DIFF {scope}: {query}")
                for x, y in zip(a, b, strict=False):
                    print(f"  {x['score']:.6f} {x['path']}\n  {y['score']:.6f} {y['path']}")
        failed += different
        slowest = "/".join(f"{max(x):.0f}" for x in times)
        print(f"{scope}: queries={len(queries)} different={different} slowest_ms={slowest}")
    return int(failed > 0)


if __name__ == "__main__":
    sys.exit(main())
