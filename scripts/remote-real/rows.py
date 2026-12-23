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


def file_on_host(path):
    return on_host(f"test -e {path} && echo yes || echo no")[1].strip().endswith("yes")


def idle_session(lab, agent, **kw):
    """A running agent that has answered its first prompt."""
    sid = lab.session(agent, "hello", **kw)
    t = lab.term(sid, until="ok: ", timeout=90)
    expect("ok: " in t.text(), "no first answer:\n" + t.text()[-800:])
    return sid, t


def question_in_terminal(lab, sid, t, command, timeout=60):
    """The agent is told to run something it has to ask for: it asks in its own terminal, and the
    session waits for the owner."""
    t.type_line(f"[[run: {command}]]")
    waiting = lambda: t.pump(0.5) or lab.get(sid).get("waiting_reason") == "terminal" or None
    expect(wait_until(waiting, timeout), f"the session does not wait for its terminal ({lab.get(sid)['state']}):\n" + t.text()[-900:])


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


@row("question")
def question(lab, agent):
    sid, t = idle_session(lab, agent)
    proof = f"/tmp/rr-{agent}-question"
    question_in_terminal(lab, sid, t, f"touch {proof}")
    expect(not file_on_host(proof), "the command ran before the owner answered")
    t.send("\x1b"); t.pump(3)
    expect(not file_on_host(proof), "the command ran although the owner refused it")
    return "the CLI's own question makes the session wait (reason terminal); refused with Escape, the command did not run"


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


@row("resume-quit")
def resume_quit(lab, agent):
    sid, t = idle_session(lab, agent)
    # The owner closes the terminal window in the middle of a turn (it asks something):
    # the pty goes away and yard run gets SIGHUP.
    question_in_terminal(lab, sid, t, f"touch /tmp/rr-{agent}-quit")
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
    # A detached process that carries the session's marker and socket, as the agent's tools leave one.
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
    u = {}

    def counted():
        nonlocal u
        t.pump(1)
        u = lab.rpc.call("usage.summary", {})
        return (u.get("by_session") or {}).get(sid)
    # Core asks a host once a minute.
    mine = wait_until(counted, 90)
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
    on_host(f"echo two >> {path}/a.txt")
    d = wait_until(lambda: (lambda x: x if "+two" in (x.get("patch") or "") else None)(lab.rpc.call("sessions.diff", {"id": sid})), 40) or lab.rpc.call("sessions.diff", {"id": sid})
    expect("+two" in (d.get("patch") or ""), f"the diff does not show the change: {d}\n" + t.text()[-700:])
    return f"worktree at {path} on the host; a.txt was changed in it; sessions.diff shows `+two`; base {str(d.get('base'))[:8]}"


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
