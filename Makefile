.PHONY: install sync format lint typecheck check test precommit check-versions release-check \
	rust-format rust-check rust-test rust-build rust-precommit

# Install dependencies (alias for sync)
install: sync

# Sync dependencies
sync:
	@uv sync --all-extras

format:
	uv run ruff format .
	uv run ruff check --fix . || true

lint:
	uv run ruff check .

typecheck:
	uv run mypy src

check: lint typecheck

test: sync
	uv run pytest -v || test $$? -eq 5

precommit: sync format test check
	@echo "✓ All precommit checks passed"

# Rust port (rust/); separate from precommit, so the Python build needs no cargo
rust-format:
	cargo fmt --manifest-path rust/Cargo.toml

rust-check:
	cargo fmt --manifest-path rust/Cargo.toml --check
	cargo clippy --manifest-path rust/Cargo.toml --locked --all-targets --all-features -- -D warnings

rust-test:
	cargo test --manifest-path rust/Cargo.toml --locked --all-features

rust-build:
	cargo build --manifest-path rust/Cargo.toml --locked --release

rust-precommit: rust-format rust-check rust-test
	@echo "✓ All Rust checks passed"

check-versions:
	@bash scripts/check-versions.sh

release-check: precommit check-versions
	@echo "ready to release"
