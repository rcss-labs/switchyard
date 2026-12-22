#!/usr/bin/env python3
"""On the remote computer: starts a detached `sleep 4711` that carries the environment of one
session's agent (its session marker and agent socket), as anything an agent leaves behind does
when it escapes its sandbox. usage: leftover.py SESSION_ID"""
import glob, os, subprocess, sys

sid = sys.argv[1]
for p in glob.glob("/proc/[0-9]*"):
    try:
        env = dict(e.split(b"=", 1) for e in open(p + "/environ", "rb").read().split(b"\0") if b"=" in e)
    except OSError:
        continue
    if env.get(b"SWITCHYARD_SESSION_ID", b"").decode() == sid and b"SWITCHYARD_SOCKET" in env:
        child = subprocess.Popen(["sleep", "4711"], env={k.decode(): v.decode() for k, v in env.items()},
                                 start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL)
        print(child.pid)
        break
else:
    raise SystemExit("no process of the session found")
