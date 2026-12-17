#!/bin/bash
# Print the full Go result for a row of color.tsv.
set -euo pipefail
cd "$(dirname "$0")/../../.."
[[ "$1" =~ ^[1-9][0-9]*$ ]] || exit 2
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
ORACLE_TRANSCRIPT="$1" ORACLE_TRANSCRIPT_OUT="$tmp" tools/run_oracle.sh css_parser >/dev/null
test -s "$tmp"
cat "$tmp"
