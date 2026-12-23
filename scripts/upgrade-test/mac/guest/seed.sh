#!/usr/bin/env bash
# Seeds a running old Core (0.1.2): settings, a finished, an idle, a working and an asking agent
# (claude stand-in), an idle codex stand-in, an agent with an extra folder (the old version had
# them), and usage transcripts. The agents run in the terminals of client.py, like in an app.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
R="python3 $here/rpc.py"
j() { python3 -c 'import json,sys; x=json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"; }
$R settings.get | python3 -c '
import json, sys
s = json.load(sys.stdin)
s.update({"poll_interval_seconds": 77, "jira_base_url": "https://example.invalid", "jira_email": "owner@example.invalid",
  "jira_jql": "assignee = currentUser()", "slack_trigger_emoji": "eyes", "enabled_sources": [], "default_agent": "codex",
  "default_policy": "balanced", "plan_first_sourced": False, "plan_first_blank": False, "scratch_root": "~/sy-scratch",
  "graduate_root": "~/proj", "obsidian_export_dir": "", "sandbox_agents": False, "check_for_updates": False,
  "claude_path": sys.argv[1] + "/claude", "codex_path": sys.argv[1] + "/codex"})
s["finish_defaults"] = {k: False for k in ("open_draft_pr", "comment_back", "remove_worktree", "export_to_obsidian")}
s.pop("remote_control", None)  # an old Core does not know it
print(json.dumps({"settings": s}))' "$here" > "$HOME/settings-in.json"
$R --admin settings.save "$(cat "$HOME/settings-in.json")" >/dev/null
echo "settings saved"
# versions before 0.1.6 start with a plan unless told not to
no_plan=()
if yard new --help | grep -q -e --no-plan-first; then no_plan=(--no-plan-first); fi
new() { yard new --json --scratch ${no_plan[@]+"${no_plan[@]}"} "$@" | j 'x["id"]'; }
waitstate() { for _ in $(seq 1 100); do [[ "$($R sessions.get "{\"id\":\"$1\"}" | j 'x["state"]')" == "$2" ]] && return 0; sleep 0.3; done; echo "never $2: $1" >&2; return 1; }
ready() { for _ in $(seq 1 100); do grep -q "$2" "$HOME/term-${1:0:8}.out" 2>/dev/null && return 0; sleep 0.3; done; echo "terminal of $1 never showed $2" >&2; return 1; }
send() { python3 $here/ctl.py "$1" "$2"; }

mkdir -p ~/extra-folder
FIN=$(new --name finished-claude --agent claude)
IDLE=$(new --name idle-claude --agent claude)
WORK=$(new --name working-claude --agent claude)
ASK=$(new --name asking-claude --agent claude)
CDX=$(new --name idle-codex --agent codex)
EXTRA=$($R sessions.create '{"name":"folder-claude","workspace":{"kind":"scratch"},"agent":"claude","plan_first":false,"extra_folders":["'"$HOME"'/extra-folder"]}' | j 'x["id"]')
for s in $FIN $IDLE $WORK $ASK $CDX $EXTRA; do waitstate $s running; done
for s in $FIN $IDLE $WORK $ASK $EXTRA; do ready $s "fake agent ready"; done
ready $CDX "fake codex ready"
$R sessions.finish "{\"id\":\"$FIN\",\"steps\":{\"open_draft_pr\":false,\"comment_back\":false,\"export_to_obsidian\":false,\"remove_worktree\":false}}" >/dev/null
# an agent that ran something, one that works, one that asks something in its terminal
send $IDLE "run ls"
send $WORK work
send $ASK work
send $ASK "ask May I run make?"
waitstate $ASK waiting_on_me
waitstate $WORK running || true
sleep 3
# a usage record for two conversations
for s in $WORK $IDLE; do
  conv=$($R sessions.get "{\"id\":\"$s\"}" | j 'x.get("conversation_id") or x["id"]')
  f=$(ls ~/.claude/projects/*/$conv.jsonl | head -1)
  python3 - "$f" <<'PY'
import json, sys, datetime
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")
line = {"type": "assistant", "timestamp": now, "requestId": "req-" + sys.argv[1][-12:], "message": {"id": "msg-" + sys.argv[1][-12:], "model": "claude-sonnet-4-5", "usage": {"input_tokens": 1234, "output_tokens": 567, "cache_read_input_tokens": 8900, "cache_creation_input_tokens": 321}}}
open(sys.argv[1], "w").write(json.dumps(line) + "\n")
PY
done
cat >$HOME/ids.env <<IDS
FIN=$FIN
IDLE=$IDLE
WORK=$WORK
ASK=$ASK
CDX=$CDX
EXTRA=$EXTRA
IDS
echo "seeded: $(tr '\n' ' ' < $HOME/ids.env)"
