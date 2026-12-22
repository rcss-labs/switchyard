#!/usr/bin/env bash
# snap.sh DIR: records what the owner can see: version, settings, usage, sessions, approvals, processes.
d=$1; mkdir -p $d; here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; R="python3 $here/rpc.py"
$R system.ping > $d/ping.json 2>&1
$R settings.get > $d/settings.json 2>&1
# Core fills its usage figures from the transcripts in the background: wait for them (2 are expected).
for _ in $(seq 1 40); do [[ $($R usage.history '{"days":7}' | grep -c input_tokens) -ge 2 ]] && break; sleep 3; done
$R usage.history '{"days":7}' > $d/usage.json 2>&1
$R sessions.list | python3 -c '
import json,sys
for s in sorted(json.load(sys.stdin), key=lambda s:s["name"]):
    i=s.get("interruption") or {}
    print(s["name"], s["state"], s.get("waiting_reason"), "term=",s.get("terminal"), "cause=",i.get("cause"), "was_working=",i.get("was_working"), "fail=",s.get("failure_reason"), "rc=",bool(s.get("remote_control")), "extra=",",".join(s.get("extra_folders") or []) or "-", "conv=", s.get("conversation_id"))
' > $d/sessions.txt 2>&1
$R approvals.list '{}' | python3 -c '
import json,sys
for a in sorted(json.load(sys.stdin), key=lambda a:a["id"]):
    print(a["id"], a["session_id"], "decision=", a.get("decision"), a["capability"], a["detail"])
' > $d/approvals.txt 2>&1
$R machine.status '{"period":"hour"}' > $d/machine.json 2>&1
ps -axo pid,etime,args | grep -E 'fake-|claude|codex|switchyard|yard' | grep -v grep | grep -v 'snap.sh' > $d/procs.txt
cp -f $HOME/claude-starts.log $d/claude-starts.log 2>/dev/null || true
launchctl print "gui/$(id -u)/com.rcsslabs.switchyard.core" 2>&1 | grep -E "state =|pid =|program|path =|last exit" > $d/launchd.txt
true
