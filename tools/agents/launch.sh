#!/bin/bash
# Starts an agent on a task in the background. The log and the agent's report
# end up in target/agents/<task>/.
#
# Usage: tools/agents/launch.sh <task> [--worktree] [--gemini]
#
# A task is a file tools/agents/<task>.md. The agent is Codex (gpt-6.3-astra,
# xhigh) unless "--gemini" is given (the Antigravity CLI with Gemini 4 Neon,
# high). With "--worktree", the agent works in its own Git worktree
# (target/worktrees/<task>, on the branch "agent/<task>") instead of in this
# directory. Use that for a task that depends on a crate that another agent
# is changing, so that it builds against the last commit instead of against
# work in progress.
set -euo pipefail
task="$1"; shift
worktree=0; gemini=0
for arg in "$@"; do
  case "$arg" in
    --worktree) worktree=1;;
    --gemini) gemini=1;;
    *) echo "unknown option $arg" >&2; exit 1;;
  esac
done
root="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$root/target/agents/$task"
work="$root"
extra=()
if [ $worktree = 1 ]; then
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
export GOCACHE="$work/target/gocache"
if [ $gemini = 1 ]; then
  # In print mode the response (the report) is what is written to standard output
  nohup agy --print "$prompt" --model gemini-4-neon-high --sandbox --mode auto "${extra[@]}" \
    --log-file "$dir/log.txt" > "$dir/report.md" 2> "$dir/stderr.txt" &
else
  nohup codex exec -s workspace-write --color never "${extra[@]}" \
    -o "$dir/report.md" "$prompt" > "$dir/log.txt" 2>&1 &
fi
echo "$!" > "$dir/pid"
echo "started $task (pid $!, $([ $gemini = 1 ] && echo Gemini || echo Codex)) in $work"
