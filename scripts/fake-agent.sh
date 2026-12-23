#!/usr/bin/env bash
# A stand-in for `claude` used by scripts/e2e.sh. It takes the same arguments Core passes to
# Claude (--settings <file>, -- <prompt>) and reports to Core with the real `yard hook event`, as
# Claude does.
#
# Input lines (typed into its terminal):
#   run <command>   "run" it and report that (PostToolUse)
#   ask <question>  ask something in this terminal, as Claude's permission question (Notification)
#   work            report a turn that has started (UserPromptSubmit), so the agent shows as working
#   permit <a>[;<b>]  ask to run each command (PermissionRequest); its hook waits for the answer
#   choose          ask one question with two choices (AskUserQuestion)
#   finish <text>   report a turn that ended with that last message (Stop)
# Any other line is printed back, as what an agent at its prompt would be told.
#   exit            quit with status 0
set -euo pipefail
if [[ -n "${FAKE_AGENT_LOG:-}" ]]; then trap 'echo "$(date +%T) pid $$ exit $? args: $*" >>"$FAKE_AGENT_LOG"' EXIT; fi

settings=""
prompt=""
conv=""
resumed=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --settings) settings="$2"; shift 2 ;;
    --session-id) conv="$2"; shift 2 ;;
    --resume) conv="$2"; resumed=1; shift 2 ;;
    --) prompt="${2:-}"; shift 2 || shift ;;
    *) shift ;;
  esac
done

# report <event> [<field> <value>]...: a value starting with { is JSON. The hook of that event, exactly as Claude Code would run it.
report() {
  local event="$1" command payload
  shift
  command="$(python3 -c '
import json, shlex, sys
h = json.load(open(sys.argv[1]))["hooks"][sys.argv[2]][0]["hooks"][0]
print(shlex.join([h["command"]] + h.get("args", [])))
' "$settings" "$event")"
  payload="$(python3 -c '
import json, sys
print(json.dumps({"session_id": "agent-own-id", "hook_event_name": sys.argv[1], "cwd": ".",
                  **{k: json.loads(v) if v.startswith("{") else v
                     for k, v in zip(sys.argv[2::2], sys.argv[3::2])}}))
' "$event" "$@")"
  printf '%s' "$payload" | bash -c "$command"
}

# A dialog of a tool: its hook runs until somebody answers, and prints the decision.
ask_to_use() { # tool input-json
  (echo "decision for $1: $(report PermissionRequest tool_name "$1" tool_input "$2")") &
  sleep 0.5
}

# Like Claude, leave a transcript once there is a conversation.
if [[ -n "$conv" ]]; then
  mkdir -p "$HOME/.claude/projects/fake" && echo '{}' > "$HOME/.claude/projects/fake/$conv.jsonl"
fi
echo "fake agent ready${resumed:+ (resumed $conv)}"

[[ -n "$prompt" ]] && echo "prompt: $prompt"

while IFS= read -r line; do
  case "$line" in
    "run "*)
      echo "ran: ${line#run }"
      report PostToolUse tool_name Bash || true
      ;;
    "ask "*)
      report Notification notification_type permission_prompt message "${line#ask }" || true
      echo "asked: ${line#ask }"
      ;;
    work)
      # A turn starts: the agent is working until it is stopped.
      report UserPromptSubmit || true
      echo "working"
      ;;
    "permit "*)
      IFS=';' read -ra commands <<<"${line#permit }"
      for command in "${commands[@]}"; do
        ask_to_use Bash "{\"command\": \"$command\"}"
      done
      ;;
    choose)
      ask_to_use AskUserQuestion '{"questions": [{"question": "Which region?", "header": "Region", "multiSelect": false, "options": [{"label": "eu-west-1", "description": "where dev runs"}, {"label": "eu-central-1", "description": "nearer"}]}]}'
      ;;
    "finish "*)
      echo "${line#finish }"
      report Stop last_assistant_message "${line#finish }" || true
      ;;
    exit) exit 0 ;;
    *) echo "got: $line" ;;
  esac
done
# The terminal went away (end of input): like a real CLI hung up on, that is not a clean exit.
exit 129
