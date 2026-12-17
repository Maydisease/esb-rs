#!/bin/bash
# Starts a Codex agent on a task in the background. The log and the agent's
# report end up in target/agents/<task>/.
#
# Usage: tools/agents/launch.sh <task>      (a task is a file tools/agents/<task>.md)
set -euo pipefail
task="$1"
root="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$root/target/agents/$task"
mkdir -p "$dir" "$root/target/gocache"
prompt="$(cat "$root/tools/agents/RULES.md")

$(cat "$root/tools/agents/$task.md")"
cd "$root"
GOCACHE="$root/target/gocache" nohup codex exec -s workspace-write --color never \
  -o "$dir/report.md" "$prompt" > "$dir/log.txt" 2>&1 &
echo "$!" > "$dir/pid"
echo "started $task (pid $!), log: target/agents/$task/log.txt"
