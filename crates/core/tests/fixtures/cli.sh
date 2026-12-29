#!/bin/sh
# Fake agent CLI for directly run agents: records how it was started, leaves a conversation file
# like the real ones, and runs as its own child whatever a test puts into .switchyard/do.
if [ "$1" = "--version" ]; then
  echo "codex-cli $(cat "$HOME/.fake-codex-version" 2>/dev/null || echo 0.163.0)"
  exit 0
fi
# Core asks `--help` which flags exist (it runs with the test's home as HOME).
if [ "$1" = "--help" ]; then
  echo "Usage: claude [options]"
  [ -e "$HOME/.fake-claude-without-remote-control" ] || echo "  --remote-control [name]  Start with Remote Control"
  exit 0
fi
dir="$PWD/.switchyard"
mkdir -p "$dir"
env | sort > "$dir/env.log"
rm -f "$dir/ready"
# What an earlier run left behind (the test noted its pid) must be gone by now.
[ -s "$dir/left" ] && kill -0 "$(cat "$dir/left")" 2>/dev/null && touch "$dir/not-alone"
printf '%s\n' "$@" > "$dir/argv.log"
# A test that wants a CLI which takes its time to end puts into `slow-end` what it does last.
trap '[ -f "$dir/slow-end" ] && sleep 1 && sh "$dir/slow-end"; exit 0' TERM
echo "$$" >> "$dir/pids.log"
printf '%s\n--\n' "$*" >> "$dir/starts.log"
conv=""
prev=""
for a in "$@"; do
  case "$prev" in --session-id|--resume|resume) conv="$a" ;; esac
  prev="$a"
done
if [ -n "$conv" ] && [ ! -f "$dir/no-conversation" ]; then
  case "$*" in
  *"hook event --agent codex"*)
    sessions="${CODEX_HOME:-$HOME/.codex}/sessions/2026/01/02"
    mkdir -p "$sessions"
    log="$sessions/rollout-2026-01-02T03-04-05-$conv.jsonl"
    [ -f "$log" ] || echo '{}' > "$log" ;;
  *)
    projects="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects/fake"
    mkdir -p "$projects"
    [ -f "$projects/$conv.jsonl" ] || echo '{}' > "$projects/$conv.jsonl" ;;
  esac
fi
touch "$dir/ready"
i=0
while [ $i -lt 3000 ]; do
  if [ -f "$dir/do" ]; then
    mv "$dir/do" "$dir/doing"
    sh "$dir/doing" > "$dir/did.tmp" 2>&1
    mv "$dir/did.tmp" "$dir/did"
  fi
  [ -f "$dir/exit" ] && exit "$(cat "$dir/exit")"
  sleep 0.1
  i=$((i + 1))
done
