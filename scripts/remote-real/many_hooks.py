#!/usr/bin/env python3
"""On the remote computer: starts N hooks that wait for an owner's answer, for one running
session, exactly as the CLI's hook entries do (`yard hook ...` with the session's own agent
socket). usage: many_hooks.py SESSION_ID AGENT N   (prints the pids; leaves them running)"""
import json, os, subprocess, sys, time, glob

sid, agent, n = sys.argv[1], sys.argv[2], int(sys.argv[3])
YARD = os.path.expanduser("~/.local/bin/yard")


def agent_env():
    for p in glob.glob("/proc/[0-9]*"):
        try:
            env = dict(e.split(b"=", 1) for e in open(p + "/environ", "rb").read().split(b"\0") if b"=" in e)
        except OSError:
            continue
        if env.get(b"SWITCHYARD_SESSION_ID", b"").decode() == sid and b"SWITCHYARD_SOCKET" in env:
            return {k.decode(): v.decode() for k, v in env.items()}, os.readlink(p + "/cwd")
    raise SystemExit("no process of the session found")


env, cwd = agent_env()
pids = []
for i in range(n):
    payload = {"session_id": sid, "tool_name": "Bash", "tool_input": {"command": f"touch /tmp/many-{i}"},
               "cwd": cwd, "hook_event_name": "PreToolUse", "tool_use_id": f"many-{i}"}
    if agent == "claude":
        subprocess.run([YARD, "hook", "check", "--agent", "claude", "--session", sid], input=json.dumps(payload),
                       text=True, env=env, capture_output=True, timeout=30)
        payload["hook_event_name"] = "PermissionRequest"
        cmd = [YARD, "hook", "permission", "--agent", "claude", "--session", sid, "--wait-seconds", "3000"]
    else:
        cmd = [YARD, "hook", "check", "--agent", "codex", "--session", sid, "--wait-seconds", "3000"]
    p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=open(f"/tmp/many-{i}.out", "w"), stderr=subprocess.STDOUT, env=env, text=True)
    p.stdin.write(json.dumps(payload)); p.stdin.close()
    pids.append(p.pid)
print(" ".join(map(str, pids)))
