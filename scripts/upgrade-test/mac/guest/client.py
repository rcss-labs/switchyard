#!/usr/bin/env python3
"""A stand-in for an app, for when the real one cannot run: registers terminals and runs `yard run ID`
in a pty for every terminal_wanted. usage: client.py LOGFILE [auto|manual]; stops on SIGTERM."""
import json, os, pty, socket, sys, signal, time, threading
log = open(sys.argv[1], "a", buffering=1)
def say(*a): log.write(time.strftime("%T ") + " ".join(map(str, a)) + "\n")
path = os.environ.get("SWITCHYARD_SOCKET") or os.path.expanduser("~/Library/Application Support/Switchyard/core.sock")
s = socket.socket(socket.AF_UNIX); s.connect(path); f = s.makefile()
def call(i, m, p=None):
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": i, "method": m, "params": p or {}}) + "\n").encode())
call(1, "events.subscribe"); call(2, "terminals.register", {"client_id": "fake-app"})
procs = {}
def run(sid):
    pid, fd = pty.fork()
    if pid == 0:
        os.environ["SWITCHYARD_CLIENT_ID"] = "fake-app"; os.environ["TERM"] = "xterm-256color"
        os.execvp("yard", ["yard", "run", sid])
    procs[sid] = (pid, fd)
    say("terminal opened for", sid, "pid", pid)
    def pump():
        out = open(os.path.expanduser("~/term-%s.out" % sid[:8]), "ab", buffering=0)
        while True:
            try: d = os.read(fd, 65536)
            except OSError: d = b""
            if not d: break
            out.write(d)
        say("terminal closed for", sid)
    threading.Thread(target=pump, daemon=True).start()
signal.signal(signal.SIGTERM, lambda *a: (say("client stopping"), os._exit(0)))
auto = (sys.argv[2] if len(sys.argv) > 2 else "auto") == "auto"
for line in f:
    m = json.loads(line)
    p = m.get("params", {})
    say("event", json.dumps(m)[:300])
    if p.get("type") == "terminal_wanted" or m.get("method") == "terminal_wanted":
        sid = (p.get("data") or p).get("session_id")
        if auto and sid: run(sid)
