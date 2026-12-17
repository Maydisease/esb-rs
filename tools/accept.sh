#!/bin/bash
# The acceptance gate for a ported crate. Work that was done by an agent is
# only accepted after this passes and after a review of the code.
#
# Usage: tools/accept.sh <crate> [<crate>...]     (e.g. tools/accept.sh sourcemap)
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
failed=0
check() { # description, command...
  local description="$1"; shift
  if output="$("$@" 2>&1)"; then echo "ok    $description"; else echo "FAIL  $description"; echo "$output" | grep -v 'cargo/config\|symlink' | tail -15 | sed 's/^/      /'; failed=1; fi
}
no_warnings() { ! "$@" 2>&1 | grep -v 'cargo/config' | grep -E '^(warning|error)'; }

check "cargo fmt" cargo fmt --all -- --check
for target in "" "--target x86_64-pc-windows-gnu" "--target x86_64-unknown-linux-musl"; do
  check "clippy ${target:-(host)}" no_warnings cargo clippy --workspace --all-targets $target
done
check "clippy with nodes in the arena" no_warnings cargo clippy --workspace --all-targets --features esbuild_arena/bump-nodes
check "clippy for wasm32" no_warnings cargo clippy --workspace --lib --target wasm32-unknown-unknown
check "tests" cargo test --workspace
check "tests with nodes in the arena" cargo test --workspace --features esbuild_arena/bump-nodes
# (Oracles of other agents may be running, and their temporary files have "zz_" in the name)
check "the Go reference is unmodified" test -z "$(git -C reference/esbuild status --short | grep -v zz_)"

for crate in "$@"; do
  dir="internal/$crate"
  # A crate outside of "internal" is given as its path (e.g. "pkg/api"); its oracle is named after
  # the last part of the path
  case "$crate" in */*) dir="$crate"; crate="$(basename "$crate")";; esac
  check "$crate: no unfinished code" bash -c "! grep -rnE 'todo!\(|unimplemented!\(|#\[ignore' $dir/src $dir/tests"
  if [ -d "tools/oracle/$crate" ]; then
    golden="$dir/tests/golden/$crate.tsv"
    # The data has to be what the Go code really produces: regenerate it and compare
    cp "$golden" "$golden.before" 2>/dev/null
    check "$crate: the oracle runs" tools/run_oracle.sh "$crate" "$dir"
    check "$crate: the golden data is reproducible" cmp "$golden" "$golden.before"
    mv "$golden.before" "$golden" 2>/dev/null
    check "$crate: the golden data has at least 1000 cases" test "$(wc -l < "$golden")" -ge 1000
    check "$crate: a test reads the golden data" grep -rq "golden/$crate.tsv" "$dir/tests"
  else
    echo "note  $crate: no oracle in tools/oracle/$crate (say why in the review)"
  fi
  echo "info  $crate: $(cat $dir/src/*.rs | wc -l | tr -d ' ') lines of Rust, $(grep -rc 'unsafe' $dir/src | awk -F: '{s+=$2} END {print s}') uses of 'unsafe'"
done
exit $failed
