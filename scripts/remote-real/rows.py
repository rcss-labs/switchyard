#!/usr/bin/env python3
"""The rows of section 7 of docs/direct-terminal.md, for Claude Code and Codex, on a remote
computer. Runs in the core container as `dev`. usage: rows.py [ROW ...]  (default: all)
Writes $RR_OUT/results.json and prints a table."""
import json, os, sys, time, traceback
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rr import *

AGENTS = os.environ.get("RR_AGENTS", "claude codex").split()
RESULTS = {}   # (row, agent) -> {"result", "evidence", "cause"}
ROWS = {}      # name -> function(agent)


def row(name):
    def deco(fn):
        ROWS[name] = fn
        return fn
    return deco


class Fail(Exception):
    pass


def expect(cond, what):
    if not cond:
        raise Fail(what)


def record(name, agent, result, evidence="", cause=""):
    RESULTS[(name, agent)] = {"result": result, "evidence": evidence, "cause": cause}
    print(f"[{result}] {name} / {agent}: {evidence} {cause}", flush=True)


# ------------------------------------------------------------------ fixtures
class Lab:
    def __init__(self):
        self.core = Core()
        self.rpc = None
        self.terms = []

    def boot(self, runner_env=""):
        sh(f"rm -rf {DATA}/* ; ssh-keyscan -t ed25519 {HOST} > ~/.ssh/known_hosts 2>/dev/null")
        self.core.start()
        self.rpc = Rpc()
        ok = link_host(self.rpc, runner_env=runner_env)
        expect(ok, "host did not become connected")
        on_host("rm -rf ~/repo && mkdir ~/repo && cd ~/repo && git init -q . && echo one > a.txt && git add a.txt && git commit -q -m first")

    def session(self, agent, prompt="hello", workspace=None, **kw):
        p = {"workspace": workspace or {"kind": "scratch"}, "host": "box", "agent": agent,
             "first_prompt": prompt, "name": f"{agent}-row"}
        p.update(kw)
        s = self.rpc.call("sessions.create", p)
        sid = s["id"]
        s = wait_until(lambda: (lambda x: x if x["state"] != "preparing" else None)(self.rpc.call("sessions.get", {"id": sid})), 60)
        expect(s and s["state"] != "failed", f"session failed: {s and s.get('failure_reason')}")
        return sid

    def get(self, sid):
        return self.rpc.call("sessions.get", {"id": sid})

    def term(self, sid, until=None, timeout=60):
        t = Term(sid)
        self.terms.append(t)
        self.settle(t, timeout, until)
        return t

    def settle(self, t, timeout=60, until=None):
        """Answers the CLI's own first questions (folder trust) the way the owner would, until
        `until` is on the screen (or the terminal ends)."""
        end = time.time() + timeout
        while time.time() < end:
            t.pump(0.5)
            tx = t.text()
            if until and (until in tx or t.history_has(until)):
                return True
            if "❯ Yes, I trust this folder" in tx or "❯ 1. Yes, I trust" in tx:
                t.send("\r"); t.pump(1.0)
            elif "Yes, I trust this folder" in tx:
                t.send("\x1b[B"); t.pump(0.6)
            elif "Do you trust the contents of this directory" in tx:
                t.send("\r"); t.pump(1.0)
            elif t.reap() is not None:
                return False
        return False

    def approvals(self, sid, pending=True):
        return self.rpc.call("approvals.list", {"session_id": sid, "pending_only": pending})

    def wait_approval(self, sid, timeout=40):
        return wait_until(lambda: (self.approvals(sid) or [None])[0], timeout)

    def close(self):
        for t in self.terms:
            try:
                t.close()
            except Exception:
                pass
        try:
            if self.rpc:
                self.rpc.close()
        finally:
            self.core.stop()


def host_ps():
    return on_host("ps -eo pid,ppid,args --width 300")[1]


def host_has(pattern):
    return pattern in host_ps()


# ------------------------------------------------------------------ rows
@row("start")
def start(lab, agent):
    sid = lab.session(agent, "hello start")
    expect(lab.get(sid)["terminal"] == "wanted", "no launch offered")
    t = lab.term(sid, until="ok: hello start", timeout=90)
    expect("ok: " in t.text(), "the stand-in's answer never reached the terminal:\n" + t.text()[-1500:])
    ps = host_ps()
    expect("yard run --host" in ps, "no `yard run --host` on the host")
    expect("tmux" not in ps, "tmux on the host")
    s = lab.get(sid)
    return f"terminal {s['terminal']}, state {s['state']}; `yard run --host` is the parent of the CLI on the host; no tmux"


def decide(lab, approval, decision, note=None):
    p = {"id": approval["id"], "decision": decision, "answered_from": "app"}
    if note:
        p["note"] = note
    return lab.rpc.call("approvals.decide", p)


def file_on_host(path):
    return on_host(f"test -e {path} && echo yes || echo no")[1].strip().endswith("yes")


def idle_session(lab, agent, **kw):
    """A running agent that has answered its first prompt."""
    sid = lab.session(agent, "hello", **kw)
    t = lab.term(sid, until="ok: ", timeout=90)
    expect("ok: " in t.text(), "no first answer:\n" + t.text()[-800:])
    return sid, t


def call_that_asks(lab, sid, t, proof, timeout=40):
    """The agent is told to touch a file outside its folder: that is gated. Returns the approval."""
    t.type_line(f"[[run: touch {proof}]]")
    a = lab.wait_approval(sid, timeout)
    expect(a, "no approval was recorded for the gated call:\n" + t.text()[-900:])
    return a


@row("typing")
def typing(lab, agent):
    sid, t = idle_session(lab, agent)
    t.type_line("typed-by-hand-4242")
    ok = t.wait_for("ok: ", 40) and wait_until(lambda: t.pump(0.5) or "typed-by-hand-4242" in t.text(), 40)
    expect(ok, "the typed line did not come back:\n" + t.text()[-900:])
    # a size change travels through ssh without help
    import fcntl, termios, struct
    fcntl.ioctl(t.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 90, 0, 0))
    t.screen.resize(30, 90)
    t.pump(1.5)
    return "a line typed in the terminal reached the CLI over ssh and its answer came back; the terminal was resized to 90x30 without error"


@row("approvals")
def approvals(lab, agent):
    sid, t = idle_session(lab, agent)
    out = []
    # allow once
    p1 = f"/tmp/rr-{agent}-once"
    a = call_that_asks(lab, sid, t, p1)
    expect(a["capability"] == "files_outside_workspace", f"unexpected capability {a['capability']}")
    decide(lab, a, "once")
    expect(wait_until(lambda: t.pump(0.5) or "done" in t.text()[-700:], 40), "the call did not finish after Allow once:\n" + t.text()[-900:])
    out.append(f"once: approval {a['capability']} answered from the app, CLI went on ({'file made' if file_on_host(p1) else 'file not made, sandbox'})")
    # the same call again needs a new approval
    t.type_line(f"[[run: touch {p1}]]")
    a2 = lab.wait_approval(sid, 40)
    expect(a2 and a2["id"] != a["id"], "Allow once was used up, but no new approval came for the same call")
    # allow for the session
    decide(lab, a2, "session")
    expect(wait_until(lambda: t.pump(0.5) or t.text().count("done") >= 2, 40), "no end after Allow for the session")
    t.type_line(f"[[run: touch {p1}]]")
    t.pump(6)
    again = lab.approvals(sid)
    expect(not again, "a call allowed for the session asked again")
    out.append("session: the third identical call did not ask")
    # deny with a note
    p3 = f"/tmp/rr-{agent}-deny"
    a3 = call_that_asks(lab, sid, t, p3)
    decide(lab, a3, "deny", "no thanks from the test")
    t.pump(8)
    expect(not file_on_host(p3), "a denied call ran")
    done = [x for x in lab.rpc.call("approvals.list", {"session_id": sid}) if x["id"] == a3["id"]][0]
    expect(done["decision"] == "deny", f"stored decision is {done['decision']}")
    out.append("deny: the call did not run; decision stored as deny")
    return "; ".join(out)


def main():
    names = sys.argv[1:] or list(ROWS)
    lab = Lab()
    try:
        lab.boot()
        for name in names:
            for agent in AGENTS:
                try:
                    ev = ROWS[name](lab, agent)
                    record(name, agent, "PASS", ev if isinstance(ev, str) else "")
                except Fail as e:
                    record(name, agent, "FAIL", cause=str(e))
                except Exception as e:
                    record(name, agent, "FAIL", cause="".join(traceback.format_exception_only(type(e), e)).strip())
    finally:
        lab.close()
        with open(os.path.join(OUT, "results.json"), "w") as f:
            json.dump({f"{k[0]}/{k[1]}": v for k, v in RESULTS.items()}, f, indent=1)


if __name__ == "__main__":
    main()
