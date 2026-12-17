#!/usr/bin/env bash
# Limes Linux/macOS/CI 验收门禁脚本
set -euo pipefail

echo "==> [1/3] Checking Rust formatting..."
cargo fmt --all -- --check

echo "==> [2/3] Running Clippy (warnings as errors)..."
cargo clippy --workspace --all-targets -- -D warnings

echo "==> [3/3] Running Workspace Tests..."
cargo test --workspace

echo "==> All Limes verification gates PASSED."
