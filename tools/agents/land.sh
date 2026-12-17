#!/bin/bash
# Commits an agent's accepted work and, if it was done in a worktree, merges
# it into main. Only the lead runs this, after the gate and the review.
#
# Usage: tools/agents/land.sh <task> <subject> <body> <path>...
set -euo pipefail
task="$1"; subject="$2"; body="$3"; shift 3
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$root/target/worktrees/$task"; [ -d "$work" ] || work="$root"
trailer="Generated with [Devin](https://devin.ai)

Co-Authored-By: Devin <158243242+devin-ai-integration[bot]@users.noreply.github.com>"
cd "$work"
git add "$@" Cargo.lock
git commit -q -m "$subject

$body

$trailer"
if [ "$work" != "$root" ]; then
  cd "$root"
  git merge --no-ff -q "agent/$task" -m "Merge the $task agent's work

$trailer"
fi
git -C "$root" log --oneline | head -1
