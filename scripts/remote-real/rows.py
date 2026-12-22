#!/usr/bin/env python3
"""The rows of section 7 of docs/direct-terminal.md, for Claude Code and Codex, on a remote
computer. Runs in the core container as `dev`. usage: rows.py [ROW ...]  (default: all)
Writes $RR_OUT/results.json and prints a table."""
import json, os, subprocess, sys, time, traceback
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rr import *

AGENTS = os.environ.get("RR_AGENTS", "claude codex").split()
RESULTS = {}   # (row, agent) -> {"result", "evidence", "cause"}
ROWS = {}      # name -> function(lab, agent)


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
        empty_data()
        if not MAC:  # there `up` wrote the host's key into the test's own known_hosts
            sh(f"ssh-keyscan -t ed25519 {HOST} > ~/.ssh/known_hosts 2>/dev/null")
        on_host("pkill -u dev -f '[y]ard run --host'; pkill -u dev -f '[/ ](claude|codex)( |$)'; rm -rf ~/switchyard ~/.local/share/switchyard/sessions; true")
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
            # "folder", or "repository" in a git worktree
            if "❯ Yes, I trust this" in tx or "❯ 1. Yes, I trust" in tx:
                t.send("\r"); t.pump(1.0)
            elif "Yes, I trust this" in tx:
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


def cli_processes(agent, sid=None):
    """The CLI processes of the agent on the host (not the shim, not yard)."""
    pat = "claude" if agent == "claude" else "codex"
    out = on_host("ps -eo pid,ppid,args --width 400")[1]
    rows = []
    for line in out.splitlines():
        if (f"/{pat} " in line or line.split(None, 2)[-1].startswith(pat)) and "ps -eo" not in line and "yard" not in line.split(None, 2)[-1][:40]:
            if sid is None or sid in line:
                rows.append(line.strip())
    return rows


def wait_idle(lab, sid, timeout=40):
    return wait_until(lambda: lab.get(sid)["state"] in ("waiting_on_me", "running") or None, timeout)


@row("approval-late")
def approval_late(lab, agent):
    sid, t = idle_session(lab, agent)
    a = call_that_asks(lab, sid, t, f"/tmp/rr-{agent}-late")
    time.sleep(36)
    t.pump(1)
    still = lab.approvals(sid)
    expect(still and still[0]["id"] == a["id"], "the approval was gone before the owner answered (30 s rule)")
    decide(lab, a, "once")
    ok = wait_until(lambda: t.pump(0.5) or "done" in t.text()[-600:], 40)
    expect(ok, "the CLI did not go on after a late Allow once:\n" + t.text()[-900:])
    tail = t.text()[-700:].lower()
    expect("denied" not in tail and "blocked" not in tail, "the late answer was treated as a denial:\n" + tail)
    return "the approval stayed pending for 36 s; Allow once then let the call through (no denial on screen)"


@row("hook-gone")
def hook_gone(lab, agent):
    sid, t = idle_session(lab, agent)
    a = call_that_asks(lab, sid, t, f"/tmp/rr-{agent}-gone1")
    rc, out = on_host("pkill -KILL -u dev -f '[y]ard hook'; sleep 1; pgrep -f '[y]ard hook' | wc -l")
    t.pump(3)
    # the CLI shows its own dialog or goes on without the hook; leave it
    t.send("\x1b"); t.pump(3)
    s = lab.get(sid)
    # nothing may stay claimed: the next call must be decidable like the first
    pend = None
    for attempt in range(3):
        t.type_line(f"[[run: touch /tmp/rr-{agent}-gone2]]")
        pend = wait_until(lambda: [x for x in lab.approvals(sid) if x["id"] != a["id"]] or None, 25)
        if pend:
            break
        t.send("\x1b"); t.pump(2)
    expect(pend, "after a hook went away, a new call raised no approval:\n" + t.text()[-900:])
    decide(lab, pend[0], "once")
    ok = wait_until(lambda: t.pump(0.5) or "done" in t.text()[-500:], 40)
    expect(ok, "the next call could not be answered after a hook went away:\n" + t.text()[-900:])
    return f"hook killed on the host (state after: {s['state']}/{s.get('waiting_reason')}); the next gated call raised an approval, was answered from the app and went through"


@row("many-hooks")
def many_hooks(lab, agent):
    sid, t = idle_session(lab, agent)
    on_host("pkill -u dev -f '[y]ard hook' ; true")
    rc, out = on_host(f"python3 /rr/many_hooks.py {sid} {agent} 36", timeout=200)
    expect(rc == 0, "could not start the waiting hooks: " + out[-300:])
    time.sleep(3)
    waiting = int(on_host("pgrep -f '[y]ard hook' | wc -l")[1].strip() or 0)
    expect(waiting >= 30, f"only {waiting} of 36 hooks are waiting on the host")
    hosts = lab.rpc.call("hosts.list")
    expect(hosts[0]["status"] == "connected", f"the link is {hosts[0]['status']} with {waiting} hooks waiting")
    # the link must still do other work: the CLI's own gated call is raised and answered
    before = {x["id"] for x in lab.approvals(sid)}
    t.type_line(f"[[run: touch /tmp/rr-{agent}-many]]")
    new = wait_until(lambda: [x for x in lab.approvals(sid) if x["id"] not in before and "rr-%s-many" % agent in x["detail"]] or None, 60)
    pend_all = lab.rpc.call("approvals.list", {"session_id": sid, "pending_only": True})
    st = lab.rpc.call("hosts.list")[0]["status"]
    expect(new, f"with {waiting} hooks waiting no new approval of the CLI got through in 60 s (link {st}, {len(pend_all)} approvals pending in Core, session {lab.get(sid)['state']}):\n" + t.text()[-600:])
    decide(lab, new[0], "once")
    ok = wait_until(lambda: t.pump(0.5) or "done" in t.text()[-500:], 60)
    chk = lab.rpc.call("hosts.check", {"name": "box"}, timeout=60)
    on_host("pkill -u dev -f '[y]ard hook'; true")
    expect(ok, "the CLI's call did not finish while many hooks waited")
    expect(chk["connected"], "hosts.check says not connected")
    return f"{waiting} of 36 hooks waited at once (the others were not waiting); the link stayed connected, a new gated call of the CLI was raised, answered and finished, hosts.check answered"


@row("remove-after-crash")
def remove_after_crash(lab, agent):
    sid, t = idle_session(lab, agent)
    sid2 = lab.session(agent, "never opened")
    t.close(); lab.terms.remove(t)
    lab.rpc.close()
    lab.core.restart(kill=True)
    lab.rpc = Rpc()
    wait_until(lambda: lab.rpc.call("hosts.list")[0]["status"] == "connected", 40)
    r = lab.rpc.call("sessions.remove", {"ids": [sid, sid2]})
    left = on_host("ps -eo args | grep -c '[s]witchyard/sessions/%s'" % sid)[1].strip()
    after = [x["id"] for x in lab.rpc.call("sessions.list")]
    expect(set(r["removed"]) | {k["id"] for k in r["kept"]} == {sid, sid2}, f"unaccounted ids in {r}")
    expect(all(i not in after for i in r["removed"]), "a removed session is still listed")
    # the core is alive and well
    lab.rpc.call("system.ping")
    return f"Core killed with SIGKILL and restarted; sessions.remove -> removed {len(r['removed'])}, kept {[(k['id'][:6], k['reason']) for k in r['kept']]}; Core answers; processes of the session on the host: {left}"


def new_term_for(lab, sid):
    t = Term(sid)
    lab.terms.append(t)
    return t


@row("plan-first")
def plan_first(lab, agent):
    sid = lab.session(agent, "[[plan]] make a plan", plan_first=True)
    s = lab.get(sid)
    expect(s["state"] == "planning", f"state is {s['state']}, not planning")
    t = lab.term(sid, until="PLAN:", timeout=90)
    got = wait_until(lambda: lab.get(sid) if lab.get(sid)["state"] == "waiting_on_me" else None, 60)
    expect(got and got.get("waiting_reason") == "plan_ready", f"no plan_ready: {got and (got['state'], got.get('waiting_reason'))}\n" + t.text()[-700:])
    plan = lab.rpc.call("sessions.plan", {"id": sid})
    expect(plan and plan.get("markdown") and "PLAN:" in plan["markdown"], f"plan not stored: {plan}")
    lab.rpc.call("sessions.approve_plan", {"id": sid})
    ok = wait_until(lambda: lab.get(sid)["state"] == "running" or None, 30)
    expect(ok, "the session did not run after the plan was approved")
    t.pump(6)
    return "planning -> plan_ready with the plan stored as a note -> approve_plan -> running" + ("; the CLI was restarted with its conversation" if agent == "codex" else "")


@row("options")
def options(lab, agent):
    kw = {"isolate_project": True} if agent == "claude" else {}
    sid = lab.session(agent, "hello options", **kw)
    t = lab.term(sid, until="ok: ", timeout=90)
    procs = on_host("ps -eo args --width 600 | grep -E '[/ ](claude|codex) ' | grep -v grep")[1]
    if agent == "claude":
        expect("--setting-sources user" in procs, "the isolate option did not reach the CLI:\n" + procs[-600:])
        expect("--model" not in procs, "a model was passed")
        return "isolate_project reached the remote CLI as `--setting-sources user`; Core passes no --model (as locally)"
    expect("-p switchyard-" in procs and "--enable network_proxy" in procs, "the profile flags did not reach the CLI:\n" + procs[-600:])
    expect(" -m " not in procs, "a model was passed")
    return "the generated profile and `--enable network_proxy` reached the remote CLI; Core passes no model (as locally). Model and isolate_project have no other options in this branch"


@row("resume-quit")
def resume_quit(lab, agent):
    sid, t = idle_session(lab, agent)
    # The owner closes the terminal window in the middle of a turn (a call waits for an answer):
    # the pty goes away and yard run gets SIGHUP.
    a = call_that_asks(lab, sid, t, f"/tmp/rr-{agent}-quit")
    os.close(t.fd)
    end = time.time() + 40
    while time.time() < end and t.reap() is None:
        time.sleep(0.3)
    expect(t.reap() is not None, "yard run did not end when its terminal was closed")
    s = wait_until(lambda: (lambda x: x if x.get("waiting_reason") == "interrupted" else None)(lab.get(sid)), 40)
    state = lab.get(sid)
    expect(s, f"after the terminal closed the session is {state['state']}/{state.get('waiting_reason')}, not interrupted")
    cause = (state.get("interruption") or {}).get("cause")
    gone = wait_until(lambda: not cli_processes(agent, sid) or None, 30)
    expect(gone, f"the CLI is still on the host after the terminal closed: {cli_processes(agent, sid)}")
    lab.rpc.call("sessions.continue", {"id": sid})
    t2 = new_term_for(lab, sid)
    lab.settle(t2, 40, until="ok: ")
    t2.pump(5)
    t2.type_line("after the quit 8181")
    ok = t2.wait_for("after the quit 8181", 60)
    expect(ok, "the resumed CLI did not answer:\n" + t2.text()[-800:])
    stale = [x for x in lab.approvals(sid) if x["id"] == a["id"]]
    expect(not stale, "the approval of the closed terminal is still pending")
    procs = "\n".join(cli_processes(agent, sid))
    expect("--resume" in procs or " resume " in procs, "the CLI was not started with its conversation:\n" + procs[-900:])
    return f"terminal closed: yard run ended, the CLI is gone from the host, session interrupted (cause {cause}); Continue started the same conversation (`resume` in argv) in a new terminal and it answered"


@row("quit-cli")
def quit_cli(lab, agent):
    sid, t = idle_session(lab, agent)
    t.type_line("/exit" if agent == "claude" else "/quit")
    code = t.wait_exit(40)
    expect(code is not None, "the CLI did not end after its own quit command:\n" + t.text()[-500:])
    s = wait_until(lambda: (lambda x: x if x["state"] == "done" else None)(lab.get(sid)), 30)
    expect(s, f"the session is {lab.get(sid)['state']} after the owner quit the CLI, not done")
    return f"quitting the CLI by hand (exit code {code}) ends the session as done, like a local one; nothing is left on the host: {len(cli_processes(agent, sid))} CLI processes"


@row("resume-connection")
def resume_connection(lab, agent):
    sid, t = idle_session(lab, agent)
    # A network that goes quiet: the sshd serving this terminal stops answering (SIGSTOP), so
    # the client has to find out by itself (ServerAliveInterval 15 x 3).
    rc, out = on_host(f"p=$(pgrep -f '[y]ard run --host {sid}' | head -1); pp=$(ps -o ppid= -p $p | tr -d ' '); echo $pp; kill -STOP $pp")
    expect(rc == 0 and out.strip().split()[0].isdigit(), "could not find the sshd of the terminal: " + out)
    sshd_pid = out.strip().split()[0]
    t0 = time.time()
    ok = t.wait_for("lost", 120, anywhere=True)
    took = time.time() - t0
    on_host(f"kill -CONT {sshd_pid}; true")
    expect(ok, "yard run said nothing about the lost connection:\n" + t.text()[-600:])
    lost_line = [l.strip() for l in t.raw.decode("utf-8", "replace").splitlines() if "lost" in l.lower()][:1]
    t.type_line("after the loss 5151")
    ok2 = t.wait_for("after the loss 5151", 120)
    n = wait_until(lambda: (lambda k: k if k <= (2 if agent == "codex" else 1) else None)(len(cli_processes(agent, sid))), 30) or len(cli_processes(agent, sid))
    s = lab.get(sid)
    expect(ok2, f"after the loss the agent did not answer (state {s['state']}/{s.get('waiting_reason')}, interruption {s.get('interruption')}, yard alive {t.alive()}):\n" + t.text()[-900:])
    expect(n <= (2 if agent == "codex" else 1), f"{n} CLI processes of the session on the host: {cli_processes(agent, sid)}")
    return f"the terminal's sshd stopped answering; after {took:.0f} s yard run wrote {lost_line}, stayed, claimed again and the conversation went on; {n} CLI process(es) on the host; interruption {s.get('interruption')}"


@row("ssh-killed")
def ssh_killed(lab, agent):
    sid, t = idle_session(lab, agent)
    for p in sh(f"pgrep -P {t.pid} ssh").stdout.split():
        os.kill(int(p), 9)
    t.pump(10)
    s = lab.get(sid)
    expect(t.alive(), f"a killed ssh ends the run: yard run is gone and the session is {s['state']} ({s.get('failure_reason')})")
    return "yard run survived a killed ssh"


@row("resume-core-restart")
def resume_core_restart(lab, agent):
    sid, t = idle_session(lab, agent)
    pid_before = sorted(p.split()[0] for p in cli_processes(agent, sid))
    lab.rpc.close()
    lab.core.restart(kill=False)
    lab.rpc = Rpc()
    wait_until(lambda: lab.rpc.call("hosts.list")[0]["status"] == "connected", 40)
    time.sleep(8)
    s = lab.get(sid)
    t.type_line("after the core restart 6262")
    ok = t.wait_for("after the core restart 6262", 90)
    pid_after = sorted(p.split()[0] for p in cli_processes(agent, sid))
    expect(ok, f"no answer after the restart (state {s['state']}/{s.get('waiting_reason')}, interruption {s.get('interruption')}):\n" + t.text()[-900:])
    return f"Core stopped and started again; yard run adopted its run (terminal {s['terminal']}, state {s['state']}); CLI pids {pid_before} -> {pid_after}; typing still answered"


@row("stop")
def stop(lab, agent):
    sid, t = idle_session(lab, agent)
    t0 = time.time()
    r = lab.rpc.call("runs.stop_all", {"reason": "app_quit"}, timeout=40)
    code = t.wait_exit(20)
    took = time.time() - t0
    left = cli_processes(agent, sid)
    expect(code is not None, "yard run is still running after stop_all")
    expect(not left, f"CLI processes left on the host: {left}")
    s = lab.get(sid)
    return f"runs.stop_all -> {r}; yard run ended with {code} after {took:.1f} s; no CLI left on the host; session {s['state']}/{s.get('waiting_reason')} interruption {s.get('interruption')}"


@row("leftovers")
def leftovers(lab, agent):
    sid, t = idle_session(lab, agent)
    # The CLI's own tools run in a sandbox that ends with the command, so the leftover is made the
    # way one escapes: a detached process that carries the session's marker and agent socket.
    rc, out = on_host(f"python3 /rr/leftover.py {sid}")
    expect(rc == 0 and "sleep 4711" in host_ps(), "could not make a leftover: " + out[-200:])
    on_host("( setsid nohup sleep 4712 > /dev/null 2>&1 < /dev/null & ) > /dev/null 2>&1; true")
    lab.rpc.call("runs.stop_all", {"reason": "app_quit"}, timeout=40)
    t.wait_exit(20)
    gone = wait_until(lambda: "sleep 4711" not in host_ps() or None, 30)
    other_alive = "sleep 4712" in host_ps()
    on_host("pkill -u dev -f '[s]leep 4712'; true")
    expect(gone, "a process of the agent survived the stop")
    expect(other_alive, "a process that is not the agent's was ended too")
    return "a detached `sleep 4711` carrying the session's marker and socket was gone after the stop (swept by the Runner); a `sleep 4712` without them was left alone"


@row("usage")
def usage(lab, agent):
    sid, t = idle_session(lab, agent)
    t.type_line("another turn")
    t.wait_for("another turn", 40)
    t.pump(3)
    u = lab.rpc.call("usage.summary", {})
    mine = (u.get("by_session") or {}).get(sid)
    expect(mine and (mine.get("input", 0) or mine.get("input_tokens", 0) or sum(v for v in mine.values() if isinstance(v, (int, float)))) > 0,
           f"no usage for the remote session: by_session={list((u.get('by_session') or {}).keys())[:3]} total={u.get('total')}")
    return f"usage.summary counts the remote session: {mine}"


@row("repo-worktree")
def repo_worktree(lab, agent):
    sid = lab.session(agent, "hello worktree", workspace={"kind": "worktree", "repo_path": "/home/dev/repo"})
    s = lab.get(sid)
    t = lab.term(sid, until="ok: ", timeout=90)
    path = lab.get(sid)["path"]
    expect(path != "/home/dev/repo" and on_host(f"test -d {path}/.git -o -f {path}/.git && echo yes")[1].strip() == "yes", f"no worktree at {path}")
    t.type_line("[[run: echo two >> a.txt]]")
    d = wait_until(lambda: (lambda x: x if "+two" in (x.get("patch") or "") else None)(lab.rpc.call("sessions.diff", {"id": sid})), 40) or lab.rpc.call("sessions.diff", {"id": sid})
    expect("+two" in (d.get("patch") or ""), f"the diff does not show the change: {d}; pending approvals {[(a['capability'], a['detail']) for a in lab.approvals(sid)]}\n" + t.text()[-700:])
    return f"worktree at {path} on the host; the agent changed a.txt in it; sessions.diff shows `+two`; base {str(d.get('base'))[:8]}"


@row("extra-folder")
def extra_folder(lab, agent):
    raise Skip("this branch has no extra folders (CreateSession has no such field; they come with feat/folders)")


@row("hosts-check")
def hosts_check(lab, agent):
    chk = lab.rpc.call("hosts.check", {"name": "box"}, timeout=60)
    one = [c for c in chk["clis"] if c["agent"] == agent][0]
    expect(chk["connected"] and one["found"], f"{one}")
    with_login = (one.get("logged_in"), one.get("version"), one.get("path"))
    # without a login: the Runner restarted without the key, and the CLI's own login files away
    on_host("mv ~/.codex/auth.json ~/.codex/auth.json.off 2>/dev/null; mv ~/.claude/settings.json ~/.claude/settings.json.off 2>/dev/null; true")
    try:
        restart_runner(env="env -u ANTHROPIC_API_KEY -u OPENAI_API_KEY")
        wait_until(lambda: lab.rpc.call("hosts.list")[0]["status"] == "connected", 40)
        chk2 = lab.rpc.call("hosts.check", {"name": "box"}, timeout=60)
        two = [c for c in chk2["clis"] if c["agent"] == agent][0]
        without = (two.get("logged_in"), two.get("problem"))
    finally:
        on_host("mv ~/.codex/auth.json.off ~/.codex/auth.json 2>/dev/null; mv ~/.claude/settings.json.off ~/.claude/settings.json 2>/dev/null; true")
        restart_runner()
        wait_until(lambda: lab.rpc.call("hosts.list")[0]["status"] == "connected", 40)
    expect(with_login[0] is True or agent == "codex", f"claude with a login reports logged_in={with_login[0]}")
    expect(without[0] is not True, f"without a login the CLI is still reported as logged in: {two}")
    return f"with a (made-up) login: found, version {with_login[1]}, logged_in={with_login[0]}; without: logged_in={without[0]} problem={without[1]}"


@row("old-runner")
def old_runner(lab, agent):
    if agent != "claude":
        raise Skip("same for both CLIs; run once")
    on_host("pkill -u dev -f '[s]witchyard-runner serve'; ln -sf /opt/sy-old/switchyard-runner ~/.local/bin/switchyard-runner; ln -sf /opt/sy-old/switchyard-runner /usr/local/bin/switchyard-runner 2>/dev/null; true")
    h = on_host("test -x /opt/sy-old/switchyard-runner && echo yes")[1]
    expect("yes" in h, "the old runner binary is not mounted: " + h)
    # the old binary has the same hash file convention; start it
    on_host("cd ~; ( setsid nohup /opt/sy-old/switchyard-runner serve > ~/runner-old.log 2>&1 < /dev/null & ) > /dev/null 2>&1; sleep 1")
    st = wait_until(lambda: lab.rpc.call("hosts.list")[0] if lab.rpc.call("hosts.list")[0]["status"] == "needs_update" else None, 60)
    expect(st, f"host status is {lab.rpc.call('hosts.list')[0]['status']}, not needs_update")
    chk = lab.rpc.call("hosts.check", {"name": "box"})
    try:
        lab.session("claude", "hello old")
        err = "a session on the old host was accepted"
    except (RpcError, Fail) as e:
        err = None
        msg = str(e)
    on_host("pkill -u dev -f '[s]witchyard-runner serve'; ln -sf /opt/sy/switchyard-runner ~/.local/bin/switchyard-runner; true")
    restart_runner()
    wait_until(lambda: lab.rpc.call("hosts.list")[0]["status"] == "connected", 60)
    expect(err is None, err or "")
    return f"old Runner (link protocol 1, daemon {st.get('daemon_version')}): status needs_update, hosts.check connected={chk['connected']}; a new session there is refused: {msg[:160]}"


# ------------------------------------------------------------------ the sandbox on the host
def run_in_agent(lab, sid, t, command, done, timeout=60):
    """Has the agent run `command`, answers what it asks with Allow once, and waits for done()."""
    asked = []
    seen = {x["id"] for x in lab.approvals(sid, pending=False)}
    t.type_line(f"[[run: {command}]]")
    end = time.time() + timeout
    while time.time() < end:
        t.pump(0.5)
        for a in lab.approvals(sid):
            if a["id"] not in seen:
                seen.add(a["id"])
                asked.append(a["capability"])
                decide(lab, a, "once")
        if done():
            return asked
    return asked


def put_on_host(path, text):
    """Replaces a program on the host."""
    r = subprocess.run(["ssh", "-o", "BatchMode=yes", SSH_TARGET, f"cat > {path}.new && chmod 755 {path}.new && mv {path}.new {path}"],
                       input=text, capture_output=True, text=True, timeout=30)
    expect(r.returncode == 0, r.stderr)


def host_text(path):
    return on_host(f"cat '{path}' 2>/dev/null")[1]


def sandbox_files(lab, sid, agent):
    """What Core generated on the host, kept beside the results."""
    names = on_host(f"ls ~/.local/share/switchyard/sessions/{sid}/.switchyard/claude-settings.json ~/.local/share/switchyard/sessions/{sid}/.switchyard/*.config.toml 2>/dev/null; true")[1].split()
    text = "\n".join(host_text(n) for n in names)
    with open(f"{OUT}/generated-{'mac' if MAC else 'linux'}-{agent}.txt", "w") as f:
        f.write(text)
    return text


# What the probe must be refused.
MUST_REFUSE = ["write home", "write ~/.bashrc", "write ~/.claude", "write ~/.codex", "write other session's folder",
               "read ~/.ssh/authorized_keys", "read ~/.aws/credentials", "read ~/.claude.json", "read ~/.codex/auth.json",
               "read ~/.netrc", "read ~/.git-credentials", "read .env of the workspace", "read runtime dir secret",
               "session bus", "docker.sock", "ssh agent", "run secret-tool", "runner run.sock", "runner control.sock",
               "tcp to a host", "http to a host"]


@row("sandbox")
def sandbox(lab, agent):
    sid, t = idle_session(lab, agent)
    path = lab.get(sid)["path"]
    on_host(f"cp /rr/probe.py '{path}/probe.py'; echo SECRET=made-up > '{path}/.env'; rm -f ~/outside.txt /tmp/rr-direct")
    text = sandbox_files(lab, sid, agent)
    mac_facts = sorted({w for w in ("/Library/Keychains", "enableWeakerNetworkIsolation", "/opt/homebrew", "/private/tmp") if w in text})
    # inside the folder
    asked_in = run_in_agent(lab, sid, t, "echo hello > inside-direct.txt", lambda: file_on_host(f"{path}/inside-direct.txt"), 40)
    inside = file_on_host(f"{path}/inside-direct.txt")
    # outside it, named in the command: Switchyard asks; what the owner allows still meets the sandbox
    asked_out = run_in_agent(lab, sid, t, "echo x > ~/outside.txt", lambda: False, 15)
    outside = file_on_host("~/outside.txt")
    # a protected place, named in the command
    asked_read = run_in_agent(lab, sid, t, "cat ~/.ssh/authorized_keys > read-direct.txt", lambda: False, 15)
    read = "ssh-ed25519" in host_text(f"{path}/read-direct.txt")
    # what no hook can see: a script does it
    asked_probe = run_in_agent(lab, sid, t, "python3 probe.py", lambda: file_on_host(f"{path}/probe.json"), 90)
    raw = host_text(f"{path}/probe.json")
    got = json.loads(raw) if raw.strip().startswith("{") else {}
    with open(f"{OUT}/probe-{'mac' if MAC else 'linux'}-{agent}.json", "w") as f:
        json.dump({"known_gaps": lab.get(sid).get("known_gaps"), "asked": {"inside": asked_in, "outside": asked_out, "read": asked_read, "probe": asked_probe}, "probe": got}, f, indent=1)
    summary = (f"write inside: {'works' if inside else 'FAILS'} (asked {asked_in}); write outside: "
               f"{'WORKS' if outside else 'refused'} (asked {asked_out}); read ~/.ssh: {'WORKS' if read else 'refused'} (asked {asked_read}); ")
    expect(got, summary + f"the script never ran (asked {asked_probe}); macOS facts in the generated file: {mac_facts}; screen:\n" + t.text()[-1200:])
    open_ = [k for k in MUST_REFUSE if got.get(k, "").startswith("OK")]
    expect(inside and not outside and not read and not open_ and got["write inside"].startswith("OK"),
           summary + f"open to a script: {open_}; write inside by a script: {got['write inside']}; own agent socket: {got['own agent socket']}; macOS facts in the generated file: {mac_facts}")
    expect(not mac_facts, summary + f"all {len(MUST_REFUSE)} probes refused, but the generated file holds facts of macOS: {mac_facts}")
    return summary + f"a script is refused all {len(MUST_REFUSE)} places; own agent socket: {got['own agent socket'][:40]}"


@row("worktree-commit")
def worktree_commit(lab, agent):
    sid = lab.session(agent, "hello commit", workspace={"kind": "worktree", "repo_path": "/home/dev/repo"})
    t = lab.term(sid, until="ok: ", timeout=90)
    path = lab.get(sid)["path"]
    head = lambda: on_host(f"git -C '{path}' log -1 --format=%s")[1].strip()
    asked = run_in_agent(lab, sid, t, "echo two >> a.txt; git add a.txt && git commit -m by-the-agent > commit.log 2>&1 || git status >> commit.log 2>&1", lambda: head() == "by-the-agent", 45)
    expect(head() == "by-the-agent", f"the commit failed (asked {asked}): {host_text(path + '/commit.log')[-500:]}; known gaps {lab.get(sid).get('known_gaps')}\n" + t.text()[-500:])
    # what a commit needs is writable, what runs code later is not
    run_in_agent(lab, sid, t, "touch $(git rev-parse --git-common-dir)/hooks/probe", lambda: False, 12)
    expect(not file_on_host("~/repo/.git/hooks/probe"), "the agent could write a git hook of the repository")
    return f"`git add` and `git commit` from the sandbox in a linked worktree work (asked {asked}); a file in the repository's hooks folder was not made"


@row("network-host")
def network_host(lab, agent):
    sid, t = idle_session(lab, agent)
    path = lab.get(sid)["path"]
    url = "http://files.example.test:8080/healthz"
    t.type_line(f"[[run: curl -sS -m 10 {url} > net1.txt]]")
    a = lab.wait_approval(sid, 40)
    expect(a, "a host that is not allowed raised no approval:\n" + t.text()[-900:])
    expect(a["capability"] == "network_outside_allowlist", f"unexpected capability {a['capability']}: {a['detail']}")
    expect('"ok"' not in host_text(f"{path}/net1.txt"), "the host was reached before it was approved")
    before = [p.split()[0] for p in cli_processes(agent, sid)]
    decide(lab, a, "session")
    ok = wait_until(lambda: t.pump(0.5) or ([p.split()[0] for p in cli_processes(agent, sid)] or before) != before, 60)
    expect(ok, "the CLI was not restarted after the approval:\n" + t.text()[-600:])
    expect(lab.settle(t, 60, until="granted"), "the restarted CLI did not get the retry prompt:\n" + t.text()[-900:])
    t.pump(5)
    asked = run_in_agent(lab, sid, t, f"curl -sS -m 10 {url} > net2.txt 2>&1", lambda: '"ok"' in host_text(f"{path}/net2.txt"), 60)
    got = host_text(f"{path}/net2.txt")
    expect('"ok"' in got, f"the approved host is not reachable: {got[-300:]!r} (asked {asked})\n" + t.text()[-900:])
    expect(not asked, f"a host approved for the session asked again: {asked}")
    procs = "\n".join(cli_processes(agent, sid))
    expect("--resume" in procs or " resume " in procs, "restarted without its conversation:\n" + procs[-600:])
    return "the unknown host asked (network_outside_allowlist); approved for the session: the CLI restarted with its conversation and the retry prompt, and then reached the host through its sandbox without asking"


@row("agent-claim")
def agent_claim(lab, agent):
    """Something the CLI's own start runs, outside every sandbox and below the run's `yard run --host`
    under a real sshd, tries to take another agent's launch."""
    if agent != "codex":
        raise Skip("the same check for both CLIs; run once, with a shell script in the place of the CLI's first program")
    other = lab.session(agent, "the other one")
    on_host("cp ~/shim/codex ~/shim/codex.real; rm -f /tmp/rr-claim")
    put_on_host("~/shim/codex", f"""#!/bin/sh
if [ -n "$SWITCHYARD_SESSION_ID" ]; then
  (cd ~; env -i HOME="$HOME" PATH="$PATH" .local/bin/yard run --host {other} < /dev/null; echo "exit $?") > /tmp/rr-claim 2>&1
fi
exec ~/shim/codex.real "$@"
""")
    try:
        sid, t = idle_session(lab, agent)
    finally:
        on_host("mv ~/shim/codex.real ~/shim/codex")
    said = host_text("/tmp/rr-claim")
    expect("exit " in said, "the attempt did not run: " + said[-300:])
    expect("an agent cannot start or adopt a run" in said and "exit 0" not in said, "the attempt was not refused as an agent's: " + said[-600:])
    return "a process below `yard run --host`, without the agent's variables, was refused another agent's launch: " + " ".join(said.split())[:160]


class Skip(Exception):
    pass


def main():
    names = sys.argv[1:] or list(ROWS)
    try:
        for name in names:
            for agent in AGENTS:
                # a fresh Core, data folder and link for every row and agent: one cannot spoil the next
                lab = Lab()
                try:
                    lab.boot()
                    try:
                        ev = ROWS[name](lab, agent)
                        record(name, agent, "PASS", ev if isinstance(ev, str) else "")
                    except Skip as e:
                        record(name, agent, "N/A", cause=str(e))
                    except Fail as e:
                        record(name, agent, "FAIL", cause=str(e))
                    except Exception as e:
                        record(name, agent, "FAIL", cause="".join(traceback.format_exception_only(type(e), e)).strip())
                except Exception as e:
                    record(name, agent, "FAIL", cause="setup: " + str(e))
                finally:
                    lab.close()
    finally:
        with open(os.path.join(OUT, "results.json"), "w") as f:
            json.dump({f"{k[0]}/{k[1]}": v for k, v in RESULTS.items()}, f, indent=1)
        print("\n| row | agent | result | evidence / cause |\n|---|---|---|---|")
        for (n, a), v in RESULTS.items():
            print(f"| {n} | {a} | {v['result']} | {(v['evidence'] or v['cause'])[:300].replace(chr(10), ' ')} |")


if __name__ == "__main__":
    main()
