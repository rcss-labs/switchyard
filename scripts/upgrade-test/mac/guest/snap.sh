#!/usr/bin/env bash
# snap.sh DIR: records what the owner can see: settings, usage, sessions, processes, tmux sockets.
d=$1; mkdir -p "$d"; here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; R="python3 $here/rpc.py"
data="$HOME/Library/Application Support/Switchyard"
$R system.ping > "$d/ping.json" 2>&1
$R settings.get > "$d/settings.json" 2>&1
# 0.1.1 fills its usage figures from the transcripts in the background: wait for them (2 are expected).
for _ in $(seq 1 40); do [[ $($R usage.history '{"days":7}' | grep -c input_tokens) -ge 2 ]] && break; sleep 3; done
$R usage.history '{"days":7}' > "$d/usage.json" 2>&1
$R sessions.list | python3 -c '
import json,sys
for s in sorted(json.load(sys.stdin), key=lambda s:s["name"]):
    i=s.get("interruption") or {}
    print(s["name"], s["state"], s.get("waiting_reason"), "term=",s.get("terminal"), "cause=",i.get("cause"), "was_working=",i.get("was_working"), "fail=",s.get("failure_reason"), "tmux=",s.get("tmux_target") or "-", "conv=", s.get("conversation_id"))
' > "$d/sessions.txt" 2>&1
ps -axo pid,etime,args | grep -E 'tmux|fake-|/claude|/codex|[Ss]witchyard|yard' | grep -v grep | grep -v 'snap.sh' > "$d/procs.txt"
ls -la "$data/tmux" > "$d/tmuxdir.txt" 2>&1
"$here/owner-bin/tmux" ls > "$d/owner-tmux.txt" 2>&1
launchctl print "gui/$(id -u)/com.rcsslabs.switchyard.core" 2>&1 | grep -E 'state =|pid =|program|path =|last exit' > "$d/launchd.txt"
true
