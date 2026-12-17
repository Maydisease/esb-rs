#!/bin/bash
# The first look at what an agent delivered: the start of its report, the
# files it changed, and the acceptance gate (only what didn't pass is shown).
#
# Usage: tools/agents/review.sh <task> <crate>...
task="$1"; shift
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$root/target/worktrees/$task"; [ -d "$work" ] || work="$root"
report="$(ls -t "$root/target/agents/$task"/report*.md | head -1)"
echo "== $task: report ($(wc -l < "$report" | tr -d ' ') lines, $(basename "$report"))"
grep -v '^\s*$' "$report" | head -${REPORT_LINES:-14} | cut -c1-${REPORT_WIDTH:-170}
cd "$work"
echo "== changed"
git status --short | sed -E 's#^(..) ((internal|tools/oracle|pkg|cmd)/[a-z_]+)/.*#\1 \2/#' | sort | uniq -c | sed 's/^ *//' | tr '\n' ';'; echo
echo "== gate (anything that is not ok)"
tools/accept.sh "$@" 2>&1 | grep -v '^ok '
