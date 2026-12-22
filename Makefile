.PHONY: install format check test precommit build scenarios check-versions release-check

# Install the three programs from this checkout into ~/.cargo/bin
install:
	cargo install --locked --path .

format:
	cargo fmt

check:
	cargo fmt --check
	cargo clippy --locked --all-targets --all-features -- -D warnings

test:
	cargo test --locked --all-features

precommit: format check test
	@echo "✓ All precommit checks passed"

build:
	cargo build --locked --release

# Walk scenarios/ with the release build and the real model
scenarios: build
	scripts/scenarios.sh target/release

check-versions:
	@bash scripts/check-versions.sh

release-check: precommit scenarios check-versions
	@echo "ready to release"
