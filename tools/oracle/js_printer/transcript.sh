#!/bin/bash
# Print the full Go result for a row of js_printer.tsv.
set -euo pipefail
cd "$(dirname "$0")/../../.."
[[ "$1" =~ ^[1-9][0-9]*$ ]] || exit 2
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
ORACLE_TRANSCRIPT="$1" ORACLE_TRANSCRIPT_OUT="$tmp" tools/run_oracle.sh js_printer >/dev/null
if test -s "$tmp"; then
  cat "$tmp"
else
  sed -n "$1"p internal/js_printer/tests/golden/js_printer.tsv
fi
