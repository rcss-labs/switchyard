#!/usr/bin/env bash
# A stand-in for `claude` used by scripts/e2e.sh. It takes the same arguments Core passes to
# Claude (--settings <file>, -- <prompt>), asks the real `yard hook check` about every command
# it is told to run, and shows a Claude-style permission dialog when the answer is "ask".
#
# Input lines (typed into its tmux pane):
#   run <command>   gate <command> through the PreToolUse hook, then "run" it
#   work            report a turn that has started (UserPromptSubmit), so the agent shows as working
#   probe           try main-only methods through $SWITCHYARD_SOCKET; prints the outcome
#   exit            quit with status 0
set -euo pipefail
if [[ -n "${FAKE_AGENT_LOG:-}" ]]; then trap 'echo "$(date +%T) pid $$ exit $? args: $*" >>"$FAKE_AGENT_LOG"' EXIT; fi

settings=""
prompt=""
conv=""
resumed=""
name=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --settings) settings="$2"; shift 2 ;;
    --session-id) conv="$2"; shift 2 ;;
    --resume) conv="$2"; resumed=1; shift 2 ;;
    -n|--name) name="$2"; shift 2 ;;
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

# Like Claude, leave a transcript once there is a conversation.
if [[ -n "$conv" ]]; then
  mkdir -p "$HOME/.claude/projects/fake" && echo '{}' > "$HOME/.claude/projects/fake/$conv.jsonl"
fi
# Claude's trust dialog: no numbers, "No, exit" preselected, arrows move, Enter confirms.
trust_dialog() {
  local on=no key rest
  while true; do
    printf '\033[H\033[2J Trust this folder?\n\n %s\n\n Files here can run code without asking. Learn more: https://code.claude.com/docs/en/permissions\n\n' "$PWD"
    if [[ $on == no ]]; then printf ' ❯ No, exit\n   Yes, I trust this folder\n'; else printf '   No, exit\n ❯ Yes, I trust this folder\n'; fi
    printf '\n enter to confirm · esc to cancel\n'
    IFS= read -rs -n1 key
    if [[ $key == $'\033' ]]; then
      IFS= read -rs -n2 rest
      if [[ $on == no ]]; then on=yes; else on=no; fi
    elif [[ -z $key ]]; then
      TRUST_ANSWER=$on
      return
    fi
  done
}
# Like the real thing, a folder it has not met gets the trust dialog first (No preselected).
if [[ ! -f .switchyard/trusted ]]; then
  mkdir -p .switchyard
  trust_dialog
  [[ "$TRUST_ANSWER" == yes ]] || exit 1
  touch .switchyard/trusted
fi
echo "fake agent ready${resumed:+ (resumed $conv)}"
printf '❯ \0337\033[2mrun the curl again\033[0m\0338\n'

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
        rule() { printf '%*s\n' 120 '' | tr ' ' "$1"; }
        printf '\n%s\n Bash command\n Run it\n\n%s\n %s\n%s\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n tab to amend · esc to cancel\n%s %s ─\n' "$(rule ─)" "$(rule ╌)" "$command" "$(rule ╌)" "$(rule ─)" "$name"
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
    work)
      # A turn starts: the agent is working until it is stopped.
      printf '{"hook_event_name":"UserPromptSubmit","session_id":"agent-own-id"}' | bash -c "$event_command" || true
      echo "working"
      ;;
    probe)
      python3 - <<'PY'
import json, os, socket
def call(method, params):
    s = socket.socket(socket.AF_UNIX); s.settimeout(10); s.connect(os.environ["SWITCHYARD_SOCKET"])
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n").encode())
    buf = b""
    while not buf.endswith(b"\n"):
        chunk = s.recv(65536)
        if not chunk: break
        buf += chunk
    return json.loads(buf)
own = os.environ["SWITCHYARD_SESSION_ID"]
tries = [("admin.unlock", None), ("sessions.list", None), ("approvals.decide", {"id": "x", "decision": "once", "answered_from": "app"}),
         ("hook.check", {"session_id": "someone-else", "tool_name": "Read", "tool_input": {}})]
refused = all("error" in call(m, p) for m, p in tries)
own_ok = call("hook.check", {"session_id": own, "tool_name": "Read", "tool_input": {"file_path": "x"}}).get("result", {}).get("mode")
print("probe: all refused" if refused else "probe: NOT REFUSED", "own hook:", own_ok)
PY
      ;;
    exit) exit 0 ;;
  esac
done
# The terminal went away (end of input): like a real CLI hung up on, that is not a clean exit.
exit 129
