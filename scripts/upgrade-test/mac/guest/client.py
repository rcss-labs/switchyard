#!/usr/bin/env python3
"""A stand-in for an app: registers terminals and runs `yard run ID` in a pty for every terminal_wanted.
Like an app it reconnects when Core is restarted, and keeps the terminals it has.
usage: client.py LOGFILE; stops on SIGTERM (closing its ptys).
Typing into a terminal, for the tests: a line "SESSION_ID text" to the unix socket ~/client.sock.
While the file ~/client-hold exists, terminals that are wanted are kept back; the line "* go" opens them."""
import json, os, pty, socket, sys, signal, time, threading
log = open(sys.argv[1], "a", buffering=1)
def say(*a): log.write(time.strftime("%T ") + " ".join(map(str, a)) + "\n")
core_path = os.environ.get("SWITCHYARD_SOCKET") or os.path.expanduser("~/Library/Application Support/Switchyard/core.sock")
procs = {}  # session id -> (pid, fd)
held = set()

def alive(pid):
    try:
        return os.waitpid(pid, os.WNOHANG) == (0, 0)
    except ChildProcessError:
        return False

def run(sid):
    if sid in procs and alive(procs[sid][0]):
        say("terminal wanted again, still running:", sid); return
    pid, fd = pty.fork()
    if pid == 0:
        os.environ["SWITCHYARD_CLIENT_ID"] = "fake-app"; os.environ["TERM"] = "xterm-256color"
        os.execvp("yard", ["yard", "run", sid])
    procs[sid] = (pid, fd)
    say("terminal opened for", sid, "pid", pid)
    def pump():
        out = open(os.path.expanduser(f"~/term-{sid[:8]}.out"), "ab", buffering=0)
        while True:
            try: d = os.read(fd, 65536)
            except OSError: d = b""
            if not d: break
            out.write(d)
        say("terminal closed for", sid)
    threading.Thread(target=pump, daemon=True).start()

def control():
    path = os.path.expanduser("~/client.sock")
    if os.path.exists(path): os.unlink(path)
    srv = socket.socket(socket.AF_UNIX); srv.bind(path); srv.listen(5)
    while True:
        c, _ = srv.accept()
        for line in c.makefile():
            sid, _, text = line.rstrip("\n").partition(" ")
            if sid == "*" and text == "go":
                for h in sorted(held): run(h)
                held.clear()
            elif sid in procs: os.write(procs[sid][1], (text + "\n").encode())
        c.close()
threading.Thread(target=control, daemon=True).start()
signal.signal(signal.SIGTERM, lambda *a: (say("client stopping"), os._exit(0)))

while True:
    try:
        s = socket.socket(socket.AF_UNIX); s.connect(core_path); f = s.makefile()
        def call(i, m, p=None):
            s.sendall((json.dumps({"jsonrpc": "2.0", "id": i, "method": m, "params": p or {}}) + "\n").encode())
        call(1, "events.subscribe"); call(2, "terminals.register", {"client_id": "fake-app"})
        say("connected to Core")
        for line in f:
            m = json.loads(line)
            p = m.get("params", {})
            if p.get("type") == "terminal_wanted" or m.get("method") == "terminal_wanted":
                sid = (p.get("data") or p).get("session_id")
                say("terminal_wanted", sid)
                if sid and os.path.exists(os.path.expanduser("~/client-hold")): held.add(sid); say("held back", sid)
                elif sid: run(sid)
        say("Core closed the connection")
    except OSError as e:
        pass
    time.sleep(1)
