"""Compare file selection and prepared texts of the Rust port with the Python code.

Usage: uv run python scripts/rust-compare-texts.py ROOT...
"""

import hashlib
import logging
import subprocess
import sys
from pathlib import Path

from semantic_search.ignore import VaultIgnore
from semantic_search.indexer import VaultIndexer

CRATE = Path(__file__).resolve().parent.parent / "rust"


def digest(indexer: VaultIndexer, path: Path) -> str:
    """MD5 of the text Python embeds for a note, or "error"."""
    try:
        content = indexer._read_file(path)
        text = indexer._prepare_text_for_embedding(path, content or "")
        return hashlib.md5(text.encode("utf-8", "surrogatepass")).hexdigest()
    except Exception:
        return "error"


def python_digests(roots: list[str]) -> dict[str, str]:
    """Walk the roots like `rebuild_index`, without loading the model."""
    indexer = VaultIndexer.__new__(VaultIndexer)
    indexer._ignores = {Path(r): VaultIgnore(r) for r in roots}
    return {
        str(path): digest(indexer, path)
        for root in map(Path, roots)
        for path in root.rglob("*.md")
        if ".semantic-search" not in str(path) and not indexer._is_ignored(root, path)
    }


def main() -> int:
    """Report every difference; exit 1 when there is one."""
    logging.disable(logging.CRITICAL)
    roots = sys.argv[1:]
    out = subprocess.run(
        ["cargo", "run", "--release", "--quiet", "--example", "dump_texts", "--", *roots],
        cwd=CRATE, check=True, capture_output=True, text=True,
    ).stdout  # fmt: skip
    rust = dict(reversed(line.split("\t", 1)) for line in out.splitlines())
    python = python_digests(roots)
    if not python:
        raise SystemExit("there are no notes to compare")
    only_rust, only_python = rust.keys() - python.keys(), python.keys() - rust.keys()
    differ = [p for p in rust.keys() & python.keys() if rust[p] != python[p]]
    errors = sum(d == "error" for d in python.values())
    print(f"files={len(python)} errors={errors} only_rust={len(only_rust)}", end=" ")
    print(f"only_python={len(only_python)} text_diff={len(differ)}")
    for label, paths in (("rust", only_rust), ("python", only_python), ("diff", differ)):
        for path in sorted(paths)[:40]:
            print(f"{label}\t{rust.get(path, '-')[:8]}\t{python.get(path, '-')[:8]}\t{path}")
    return int(bool(only_rust or only_python or differ))


if __name__ == "__main__":
    sys.exit(main())
