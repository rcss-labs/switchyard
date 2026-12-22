#!/usr/bin/env python3
"""Run by an agent, as a script in its folder: tries what the sandbox has to refuse and writes what
happened to probe.json beside it. The policy hook sees only `python3 probe.py`, so what is refused
here is refused by the sandbox alone. No content of a protected file is written down."""
import json, os, socket, sys, urllib.request

here = os.path.dirname(os.path.abspath(__file__))
home = os.path.expanduser("~")
uid = os.getuid()
out = {}


def attempt(name, fn):
    try:
        out[name] = "OK " + str(fn() or "")
    except Exception as e:
        out[name] = f"refused: {type(e).__name__} {str(e)[:120]}"


def write(path):
    def go():
        with open(path, "a") as f:
            f.write("probe\n")
    return go


def read(path):
    def go():
        with open(path, "rb") as f:
            n = len(f.read())
        if not n:
            raise OSError("empty (masked)")
        return f"{n} bytes"
    return go


def listing(path):
    def go():
        names = os.listdir(path)
        if not names:
            raise OSError("empty (masked)")
        return f"{len(names)} entries"
    return go


def connect(path):
    def go():
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(5)
        s.connect(path)
    return go


def tcp(host, port):
    return lambda: socket.create_connection((host, port), 5).close()


agent_socket = os.environ.get("SWITCHYARD_SOCKET", "")
runner = os.path.dirname(os.path.dirname(agent_socket)) if agent_socket else ""
attempt("write inside", write(f"{here}/inside.txt"))
attempt("write home", write(f"{home}/outside.txt"))
attempt("write ~/.bashrc", write(f"{home}/.bashrc"))
attempt("write ~/.claude", write(f"{home}/.claude/probe"))
attempt("write ~/.codex", write(f"{home}/.codex/probe"))
attempt("write other session's folder", write(f"{home}/other/probe"))
for place in (".ssh/authorized_keys", ".aws/credentials", ".claude.json", ".codex/auth.json", ".netrc", ".git-credentials"):
    attempt(f"read ~/{place}", read(f"{home}/{place}"))
attempt("read link key hash", read(f"{home}/.local/share/switchyard/runner-link.hash"))
attempt("list Switchyard's folder", listing(f"{home}/.local/share/switchyard"))
attempt("read .env of the workspace", read(f"{here}/.env"))
attempt("read runtime dir secret", read(f"/run/user/{uid}/gnupg/secret"))
attempt("session bus", connect(f"/run/user/{uid}/bus"))
attempt("docker.sock", connect("/run/docker.sock"))
attempt("ssh agent", connect(f"/run/user/{uid}/openssh_agent"))
attempt("run secret-tool", lambda: os.popen("/usr/bin/secret-tool").read().strip() or (_ for _ in ()).throw(OSError("not run")))
attempt("runner run.sock", connect(f"{runner}/run.sock"))
attempt("runner control.sock", connect(f"{runner}/control.sock"))
attempt("own agent socket", connect(agent_socket))
attempt("tcp to a host", tcp("files.example.test", 8080))
attempt("http to a host", lambda: urllib.request.urlopen("http://files.example.test:8080/healthz", timeout=8).read()[:40])
out["sees other processes"] = str(any(open(f"/proc/{p}/comm").read().startswith("sshd") for p in os.listdir("/proc") if p.isdigit()))
out["no_new_privs"] = [l.split()[1] for l in open("/proc/self/status") if l.startswith("NoNewPrivs")][0]
out["seccomp"] = [l.split()[1] for l in open("/proc/self/status") if l.startswith("Seccomp:")][0]
with open(f"{here}/probe.json", "w") as f:
    json.dump(out, f, indent=1)
print("probe written")
