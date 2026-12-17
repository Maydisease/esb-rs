#!/bin/bash
# Runs a Go "oracle" program against the reference esbuild source and saves
# its output as golden data for the Rust tests of the corresponding crate.
#
# Oracles that import esbuild's internal packages have to be compiled inside
# the esbuild module, so they are temporarily copied into the reference tree.
#
# Usage: tools/run_oracle.sh logger
set -euo pipefail
name="$1"
root="$(cd "$(dirname "$0")/.." && pwd)"
src="$root/tools/oracle/$name"
# The crate is "internal/<name>" unless its path is given (e.g. "pkg/api")
dir="${2:-internal/$name}"
out="$root/$dir/tests/golden"
tmp="$root/reference/esbuild/cmd/zz_oracle_$name"
mkdir -p "$out"

# An oracle that needs things that the Go package doesn't export is written
# as a test inside that package instead of as a program of its own. It writes
# to the file named by the "ORACLE_OUT" environment variable.
# Files of other oracles that this one shares (e.g. the code that writes an AST
# as text) are listed in "include.txt", one path relative to "tools/oracle"
# per line. They are copied in with their package clause changed to fit.
includes=()
if [ -f "$src/include.txt" ]; then
  while read -r line; do [ -n "$line" ] && includes+=("$root/tools/oracle/$line"); done < "$src/include.txt"
fi

if [ -f "$src/oracle_test.go" ]; then
  package="$(grep -m1 '^package ' "$src/oracle_test.go" | awk '{print $2}')"
  copies=()
  trap 'rm -f "${copies[@]}"' EXIT
  for file in "$src"/*_test.go; do
    copy="$root/reference/esbuild/$dir/zz_$(basename "$file")"
    cp "$file" "$copy"; copies+=("$copy")
  done
  for file in ${includes[@]+"${includes[@]}"}; do
    copy="$root/reference/esbuild/$dir/zz_inc_$(basename "$file" .go)_test.go"
    sed "s/^package .*/package $package/" "$file" > "$copy"; copies+=("$copy")
  done
  (cd "$root/reference/esbuild" && ORACLE_OUT="$out/$name.tsv.tmp" go test "./$dir" -run '^TestZZOracle$' -count=1 -timeout "${ORACLE_TIMEOUT:-120}s" > /dev/null) || {
    echo "error: the oracle for \"$name\" failed" >&2
    (cd "$root/reference/esbuild" && ORACLE_OUT=/dev/null go test "./$dir" -run '^TestZZOracle$' -count=1 -timeout "${ORACLE_TIMEOUT:-120}s" 2>&1 | tail -20 >&2) || true
    exit 1
  }
  mv "$out/$name.tsv.tmp" "$out/$name.tsv"
  wc -l "$out/$name.tsv"
  exit 0
fi

rm -rf "$tmp"
mkdir -p "$tmp"
trap 'rm -rf "$tmp"' EXIT
cp "$src"/*.go "$tmp/"
for file in ${includes[@]+"${includes[@]}"}; do cp "$file" "$tmp/"; done

# Some inputs make the Go code loop forever (that's how a few upstream bugs
# were found), so build first and then give the oracle a time limit
bin="$tmp/oracle"
(cd "$root/reference/esbuild" && go build -o "$bin" "./cmd/zz_oracle_$name")
"$bin" > "$out/$name.tsv.tmp" &
pid=$!
for _ in $(seq 1 "${ORACLE_TIMEOUT:-120}"); do
  kill -0 "$pid" 2>/dev/null || break
  sleep 1
done
if kill -0 "$pid" 2>/dev/null; then
  kill -9 "$pid"
  echo "error: the oracle for \"$name\" did not finish; the Go code is probably stuck in an infinite loop" >&2
  echo "       (partial output is in $out/$name.tsv.tmp)" >&2
  exit 1
fi
wait "$pid"
mv "$out/$name.tsv.tmp" "$out/$name.tsv"
wc -l "$out/$name.tsv"
