#!/bin/bash
# Breaks one line of a crate on purpose, runs the crate's tests, says if a
# test noticed, and puts the file back. A mutation that makes the tests hang
# counts as noticed.
#
# Usage: tools/agents/mutate.sh <task> <crate dir> <file in src/> <sed expression> [<description>]
# Example: tools/agents/mutate.sh renamer internal/renamer lib.rs '621s/tries = 1/tries = 2/'
task="$1"; dir="$2"; file="$3"; expr="$4"; description="${5:-$expr}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$root/target/worktrees/$task"; [ -d "$work" ] || work="$root"
cd "$work" || exit 1
path="$dir/src/$file"
backup="$(mktemp)"
cp "$path" "$backup"
trap 'cp "$backup" "$path"; rm -f "$backup"' EXIT
sed -i '' "$expr" "$path"
if cmp -s "$path" "$backup"; then echo "DID NOT APPLY: $description"; exit 2; fi
package="$(grep -m1 '^name' "$dir/Cargo.toml" | sed 's/.*"\(.*\)"/\1/')"
out="$(mktemp)"
CARGO_TARGET_DIR="$work/target/lead" cargo test -p "$package" > "$out" 2>&1 &
pid=$!
for _ in $(seq 1 ${MUTATE_TIMEOUT:-150}); do kill -0 $pid 2>/dev/null || break; sleep 1; done
if kill -0 $pid 2>/dev/null; then
  pkill -P $pid 2>/dev/null; kill $pid 2>/dev/null; pkill -f "$work/target/lead/debug/deps/" 2>/dev/null
  echo "caught (the tests hang): $description"
elif grep -q 'error\[' "$out"; then echo "DOES NOT COMPILE: $description"
elif grep -q 'FAILED' "$out"; then echo "caught by $(grep -o '^test [^ ]* \.\.\. FAILED' "$out" | awk '{print $2}' | sort -u | head -3 | tr '\n' ' '): $description"
else echo "NOT CAUGHT: $description"; fi
rm -f "$out"
