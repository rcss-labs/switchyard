#!/usr/bin/env bash
# Seeds a running v0.1.1 Core: settings, a finished, an idle, a working and an approval-waiting agent
# (claude stand-in), plus an idle codex stand-in; a usage transcript; the owner's own tmux session.
set -euo pipefail
R="python3 /opt/up/rpc.py"
j() { python3 -c 'import json,sys; x=json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"; }
$R --admin settings.save '{"settings":{"poll_interval_seconds":77,"jira_base_url":"https://example.invalid","jira_email":"owner@example.invalid","jira_jql":"assignee = currentUser()","slack_trigger_emoji":"eyes","enabled_sources":[],"default_agent":"codex","default_policy":"balanced","plan_first_sourced":false,"plan_first_blank":false,"scratch_root":"~/sy-scratch","graduate_root":"~/proj","finish_defaults":{"open_draft_pr":false,"comment_back":false,"remove_worktree":false,"export_to_obsidian":false},"obsidian_export_dir":"","sandbox_agents":false,"check_for_updates":false,"claude_path":"/opt/up/claude","codex_path":"/opt/up/codex"}}' >/dev/null
echo "settings saved"
new() { yard new --json --scratch --no-plan-first "$@" | j 'x["id"]'; }
S=/home/tester/.local/share/switchyard/tmux/server.sock
waitstate() { for _ in $(seq 1 100); do [[ "$($R sessions.get "{\"id\":\"$1\"}" | j 'x["state"]')" == "$2" ]] && return 0; sleep 0.3; done; echo "never $2: $1" >&2; return 1; }
ready() { for _ in $(seq 1 100); do tmux -S $S capture-pane -p -t "=$1:" 2>/dev/null | grep -q "$2" && return 0; sleep 0.3; done; echo "pane $1 never showed $2" >&2; tmux -S $S capture-pane -p -t "=$1:" >&2 || true; return 1; }
tgt() { $R sessions.get "{\"id\":\"$1\"}" | j 'x["tmux_target"]'; }
send() { tmux -S $S send-keys -t "=$(tgt $1):" -l -- "$2"; tmux -S $S send-keys -t "=$(tgt $1):" Enter; }

FIN=$(new --name finished-claude --agent claude)
IDLE=$(new --name idle-claude --agent claude)
WORK=$(new --name working-claude --agent claude)
APPR=$(new --name approval-claude --agent claude)
CDX=$(new --name idle-codex --agent codex)
for s in $FIN $IDLE $WORK $APPR $CDX; do waitstate $s running; done
for s in $FIN $IDLE $WORK $APPR; do ready "$(tgt $s)" "fake agent ready"; done
ready "$(tgt $CDX)" "fake codex ready"
$R sessions.finish "{\"id\":\"$FIN\",\"steps\":{\"open_draft_pr\":false,\"comment_back\":false,\"export_to_obsidian\":false,\"remove_worktree\":false}}" >/dev/null
send $WORK work
send $APPR "run curl https://upgrade.example/x"
waitstate $WORK running || true
sleep 3
# a usage record for the working agent's conversation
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
# the owner's own tmux session, in its own unit (like a terminal tab of the owner)
systemd-run --user --unit=owner-tmux --collect -p KillMode=process tmux new-session -d -s owner-own 'echo owner-own-shell; sleep 100000' >/dev/null 2>&1 || tmux new-session -d -s owner-own 'sleep 100000'
cat >$HOME/ids.env <<IDS
FIN=$FIN
IDLE=$IDLE
WORK=$WORK
APPR=$APPR
CDX=$CDX
IDS
echo "seeded: $(cat $HOME/ids.env | tr '\n' ' ')"
