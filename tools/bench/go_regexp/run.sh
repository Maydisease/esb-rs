#!/bin/bash
# Usage: tools/bench/go_regexp/run.sh
# Each row is one pass over 100,000 inputs. "mixed" has 10% malformed UTF-8.
# The Rust driver checks each result against the Go count and checksum.
set -euo pipefail
cd "$(dirname "$0")/../../.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target/agent-go_regexp}"
export GOCACHE="${GOCACHE:-$PWD/target/gocache}"
mkdir -p "$CARGO_TARGET_DIR"
tmp="$(mktemp -d "$CARGO_TARGET_DIR/regexp-bench.XXXXXXXX")"
trap 'rm -rf "$tmp"' EXIT
go build -o "$tmp/go" tools/bench/go_regexp/main.go
cargo build --locked --release -q -p esbuild_go_regexp --example bench
echo "== $(go version)"
"$tmp/go" "$tmp/corpus"
echo "== $(rustc --version)"
"$CARGO_TARGET_DIR/release/examples/bench" "$tmp/corpus"
