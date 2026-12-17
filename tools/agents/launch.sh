#!/bin/bash
# Starts a Codex agent on a task in the background. The log and the agent's
# report end up in target/agents/<task>/.
#
# Usage: tools/agents/launch.sh <task> [--worktree]
#
# A task is a file tools/agents/<task>.md. With "--worktree", the agent works
# in its own Git worktree (target/worktrees/<task>, on the branch
# "agent/<task>") instead of in this directory. Use that for a task that
# depends on a crate that another agent is changing, so that it builds
# against the last commit instead of against work in progress.
set -euo pipefail
task="$1"
root="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$root/target/agents/$task"
work="$root"
extra=()
if [ "${2:-}" = "--worktree" ]; then
  work="$root/target/worktrees/$task"
  git -C "$root" worktree add -q "$work" -b "agent/$task"
  mkdir -p "$work/reference"
  ln -s "$root/reference/esbuild" "$work/reference/esbuild"

  # Oracles copy a temporary directory into the Go reference
  extra=(--add-dir "$root/reference/esbuild")
fi
mkdir -p "$dir" "$work/target/gocache"
prompt="$(cat "$root/tools/agents/RULES.md")

$(cat "$root/tools/agents/$task.md")"
cd "$work"
GOCACHE="$work/target/gocache" nohup codex exec -s workspace-write --color never "${extra[@]}" \
  -o "$dir/report.md" "$prompt" > "$dir/log.txt" 2>&1 &
echo "$!" > "$dir/pid"
echo "started $task (pid $!) in $work, log: target/agents/$task/log.txt"
