#!/bin/bash
# Sends an agent's work back to it with a message, in the same conversation.
# The new report is target/agents/<task>/report<N>.md.
#
# Usage: tools/agents/resume.sh <task> <file with the message>
set -euo pipefail
task="$1"; message="$(cat "$2")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
dir="$root/target/agents/$task"
work="$root/target/worktrees/$task"; extra=()
[ -d "$work" ] || work="$root"
# Older worktrees share the Go reference of the main directory through a link
[ -L "$work/reference/esbuild" ] && extra=(--add-dir "$root/reference/esbuild")
n=$(( $(ls "$dir" | grep -c '^report') + 1 ))
id_pattern='[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
cd "$work"
export GOCACHE="$work/target/gocache"
if [ -e "$dir/stderr.txt" ]; then
  # A Gemini agent: its conversation is the ID that its log mentions most
  id="$(grep -oE "$id_pattern" "$dir/log.txt" | sort | uniq -c | sort -rn | head -1 | awk '{print $2}')"
  nohup agy --print "$message" --conversation "$id" --model gemini-4-neon-high --sandbox --mode auto ${extra[@]+"${extra[@]}"} \
    --log-file "$dir/log$n.txt" > "$dir/report$n.md" 2> "$dir/stderr$n.txt" &
else
  id="$(grep -m1 'session id:' "$dir/log.txt" | grep -oE "$id_pattern")"
  nohup codex exec -s workspace-write --color never ${extra[@]+"${extra[@]}"} -o "$dir/report$n.md" resume "$id" "$message" > "$dir/log$n.txt" 2>&1 &
fi
echo "$!" > "$dir/pid"
echo "resumed $task (conversation $id, pid $!), report: target/agents/$task/report$n.md"
