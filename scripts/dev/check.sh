#!/usr/bin/env bash
# Local quality gate: the same checks CI runs.
# Set APKG_TEST_REGISTRY=localhost:5000 to include the end-to-end registry tests.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
