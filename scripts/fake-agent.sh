#!/usr/bin/env bash
# A stand-in for `claude` used by scripts/e2e.sh. It takes the same arguments Core passes to
# Claude (--settings <file>, -- <prompt>), asks the real `yard hook check` about every command
# it is told to run, and shows a Claude-style permission dialog when the answer is "ask".
#
# Input lines (typed into its tmux pane):
#   run <command>   gate <command> through the PreToolUse hook, then "run" it
#   exit            quit with status 0
set -euo pipefail

settings=""
prompt=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --settings) settings="$2"; shift 2 ;;
    --) prompt="${2:-}"; shift 2 || shift ;;
    *) shift ;;
  esac
done

# The hook command exactly as Claude Code would run it.
hook_command="$(python3 -c '
import json, sys
import shlex
h = json.load(open(sys.argv[1]))["hooks"]["PreToolUse"][0]["hooks"][0]
print(shlex.join([h["command"]] + h.get("args", [])))
' "$settings")"
event_command="$(python3 -c '
import json, sys
import shlex
h = json.load(open(sys.argv[1]))["hooks"]["Stop"][0]["hooks"][0]
print(shlex.join([h["command"]] + h.get("args", [])))
' "$settings")"

echo "fake agent ready"

if [[ "$prompt" == *"Plan first"* ]]; then
  payload="$(python3 -c 'import json; print(json.dumps({"hook_event_name": "Stop", "last_assistant_message": "# Plan\n1. do the thing"}))')"
  printf '%s' "$payload" | bash -c "$event_command"
  echo "plan sent"
fi

pretool_json() {
  python3 -c '
import json, sys
print(json.dumps({"session_id": "agent-own-id", "hook_event_name": "PreToolUse", "cwd": ".",
                  "tool_name": "Bash", "tool_input": {"command": sys.argv[1]}}))
' "$1"
}

while IFS= read -r line; do
  case "$line" in
    "run "*)
      command="${line#run }"
      decision="$(pretool_json "$command" | bash -c "$hook_command" | python3 -c '
import json, sys
print(json.load(sys.stdin)["hookSpecificOutput"]["permissionDecision"])')"
      if [[ "$decision" == "ask" ]]; then
        printf '\nBash command\n\n  %s\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No, and tell Claude what to do differently (esc)\n' "$command"
        IFS= read -r -n1 key
        if [[ "$key" == "1" ]]; then decision=allow; else decision=deny; fi
        echo "key: $key"
      fi
      echo "decision: $decision for: $command"
      if [[ "$decision" == "allow" ]]; then
        echo "ran: $command"
        printf '{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":%s}}' \
          "$(python3 -c 'import json,sys; print(json.dumps(sys.argv[1]))' "$command")" \
          | bash -c "$event_command" || true
      fi
      ;;
    exit) exit 0 ;;
  esac
done
