#!/usr/bin/env python3
"""The scenario of `scripts/opencode-real.sh test`, run in its container as tester.

It starts provider.py and a Core of its own, makes an OpenCode agent in a folder of its own,
runs it through `yard run` in tmux, and checks what the design promises from the first message
to the stop, and that a repository's own configuration does not run while its rules are sent. Each check prints "ok ..." or "FAILED ...". Exit 1 when one failed.
Python standard library only. Nothing here changes Core or yard: what they do is the finding.
"""
import base64
import json
import os
import signal
import socket
import subprocess
import sys
import time
import urllib.request
import uuid

HOME = "/home/tester"
BIN = f"{HOME}/switchyard"
CORE = f"{BIN}/switchyard-core"
YARD = f"{BIN}/yard"
RUN = f"{HOME}/core-run"
SOCK = f"{RUN}/core.sock"
DATA = f"{HOME}/core-data"
LOGS = f"{HOME}/logs"
PROJECT = f"{HOME}/work/project"
PROVIDER = f"{HOME}/provider.py"
PROVIDER_LOG = f"{LOGS}/provider.log"
PORT = 4200
OPENCODE = "/opt/opencode/opencode"
# A repository and a worktree of it, whose own configuration would run programs and allow all.
SAFE = f"{HOME}/work/safe"
REPO = f"{SAFE}/repo"
TREE = f"{SAFE}/tree"
MARKERS = {"plugin": "/tmp/marker-plugin", "mcp": "/tmp/marker-mcp"}
MCP_PROGRAM = "/tmp/trial-mcp.sh"
RULES = ("RULE-ROOT", "RULE-PARENT", "RULE-GLOBAL")
PATH = "/opt/opencode:/usr/local/bin:/usr/bin:/bin"
SCREEN = "screen"

FIRST = "CASE:plain marker-A1 the first words of the owner"
MARK_A, MARK_B, MARK_C, MARK_D, MARK_E, MARK_F = (
    "marker-A1", "marker-B2", "marker-C3", "marker-D4", "marker-E5", "marker-F7")
PLAIN_ANSWER = "Hello from the stand-in provider."
SHELL_ANSWER = "Finished the case shell."
# The switch to Codex and back: a folder of its own, the fake Codex and what it records.
SWITCH_FOLDER = f"{HOME}/work/switch"
SWITCH_FIRST = "CASE:plain marker-S1 the first words of the switch"
MARK_S1 = "marker-S1"
FAKE_CODEX = f"{HOME}/fakebin/codex"
CODEX_STARTS = f"{HOME}/fake-codex/starts.jsonl"
CODEX_ANSWER = "Codex stand-in answer."

failures = []


class Timeout(Exception):
    pass


class Rpc(Exception):
    pass


def ok(name, detail=""):
    print(f"ok {name}" + (f": {detail}" if detail else ""), flush=True)


def failed(name, detail):
    failures.append(name)
    print(f"FAILED {name}: {detail}", flush=True)


def check(name, probe):
    """Runs one check. A timeout or an error from Core is a failed check, not a crash."""
    try:
        probe()
    except Exception as error:  # noqa: BLE001 - every failure of a check is reported as one line
        failed(name, f"{type(error).__name__}: {error}")


# ------------------------------------------------------------------ Core, by JSON-RPC lines

_ids = [0]


def rpc(method, params=None, timeout=15.0):
    _ids[0] += 1
    rid = _ids[0]
    line = json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}})
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(timeout)
        sock.connect(SOCK)
        sock.sendall((line + "\n").encode())
        buffer = b""
        while True:
            chunk = sock.recv(65536)
            if not chunk:
                raise OSError("Core closed the connection")
            buffer += chunk
            while b"\n" in buffer:
                raw, buffer = buffer.split(b"\n", 1)
                obj = json.loads(raw)
                if "method" in obj or obj.get("id") != rid:
                    continue
                if "error" in obj:
                    raise Rpc(f"{method} answered {obj['error']}")
                return obj.get("result")


def get(sid):
    return rpc("sessions.get", {"id": sid})


def wait(what, secs, probe):
    """Returns the first truthy value of probe within secs; a Core that is away counts as not yet."""
    end = time.time() + secs
    while time.time() < end:
        try:
            value = probe()
        except (Rpc, OSError):
            value = None
        if value:
            return value
        time.sleep(0.2)
    raise Timeout(f"not within {secs} s: {what}")


def states_until(sid, secs, done):
    """Polls the session until done(session); returns it and the states seen in order."""
    seen, end = [], time.time() + secs
    while time.time() < end:
        session = get(sid)
        if not seen or seen[-1] != session["state"]:
            seen.append(session["state"])
        if done(session):
            return session, seen
        time.sleep(0.2)
    raise Timeout(f"state not reached within {secs} s; states seen {seen}")


def open_question(sid, secs, what):
    return wait(what, secs, lambda: get(sid).get("question") or None)


def question_over(sid, secs):
    wait("the question to be over", secs, lambda: get(sid).get("question") is None)


# ------------------------------------------------------------------ the provider's log


def provider_requests():
    try:
        with open(PROVIDER_LOG) as log:
            return [json.loads(line) for line in log if line.strip()]
    except FileNotFoundError:
        return []


def tooled():
    """The requests that carry tools: OpenCode's title requests carry none and do not count."""
    return [r for r in provider_requests() if r["body"].get("tools")]


def text_of(message):
    content = message.get("content")
    if isinstance(content, list):
        return " ".join(part.get("text", "") for part in content if isinstance(part, dict))
    return content or ""


def owner_count(request, marker):
    return sum(1 for m in request["body"]["messages"]
               if m.get("role") == "user" and marker in text_of(m))


def turn_of(marker):
    """The newest request with the marker's owner message, and the messages from that one on."""
    for request in reversed(tooled()):
        messages = request["body"]["messages"]
        found = [i for i, m in enumerate(messages)
                 if m.get("role") == "user" and marker in text_of(m)]
        if found:
            return request, messages[found[-1]:]
    return None, []


def answered(marker, words):
    """Whether the provider's answer `words` came in the turn of the marker."""
    return any(r.get("step") == ["text", words] and owner_count(r, marker) for r in tooled())


def tool_outputs_after(marker):
    _, tail = turn_of(marker)
    return [text_of(m) for m in tail if m.get("role") == "tool"]


def ran(marker):
    return any("trial-shell-ran" in out for out in tool_outputs_after(marker))


# ------------------------------------------------------------------ the screen, in tmux


def tmux(*args):
    return subprocess.run(["tmux", *args], capture_output=True, text=True, check=False)


def screen_text():
    return tmux("capture-pane", "-p", "-t", SCREEN).stdout


def open_screen(sid):
    tmux("kill-session", "-t", SCREEN)
    command = (f"env -i HOME={HOME} PATH={PATH} TERM=xterm-256color "
               f"{YARD} --socket {SOCK} run {sid}; echo EXITED $?; sleep 600")
    tmux("new-session", "-d", "-s", SCREEN, "-x", "130", "-y", "40", command)


def close_screen():
    tmux("kill-session", "-t", SCREEN)


def screen_ready():
    try:
        wait("the screen to take input", 60,
             lambda: "ctrl+p" in screen_text() or "Ask anything" in screen_text())
    except Timeout as error:
        lines = [line for line in screen_text().splitlines() if line.strip()][-6:]
        raise Timeout(f"{error}; the screen shows {lines}") from None
    time.sleep(2)


def type_line(text):
    tmux("send-keys", "-t", SCREEN, "-l", text)
    time.sleep(0.5)
    tmux("send-keys", "-t", SCREEN, "Enter")


# ------------------------------------------------------------------ processes and files


def pids():
    return [int(entry) for entry in os.listdir("/proc") if entry.isdigit()]


def named(name):
    found = []
    for pid in pids():
        try:
            with open(f"/proc/{pid}/comm") as comm:
                if comm.read().strip() == name:
                    found.append(pid)
        except OSError:
            pass
    return found


def serve_password():
    """The server's password from its environment. It is compared, never printed."""
    for pid in named("opencode"):
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as cmd:
                args = cmd.read().split(b"\0")
            if b"serve" not in args:
                continue
            with open(f"/proc/{pid}/environ", "rb") as env:
                for entry in env.read().split(b"\0"):
                    if entry.startswith(b"OPENCODE_PASSWORD="):
                        return entry.split(b"=", 1)[1]
        except OSError:
            pass
    return None


def cmdline_of(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as cmd:
            return cmd.read()
    except OSError:
        return b""


def files_under(*roots):
    for root in roots:
        for dirpath, _, names in os.walk(root):
            for name in names:
                yield os.path.join(dirpath, name)


def contains(path, needle):
    try:
        with open(path, "rb") as data:
            return needle in data.read()
    except OSError:
        return False


# ------------------------------------------------------------------ starting and stopping


def port_open(port):
    with socket.socket() as sock:
        sock.settimeout(0.5)
        return sock.connect_ex(("127.0.0.1", port)) == 0


def start_provider():
    log = open(f"{LOGS}/provider.stderr", "ab")
    process = subprocess.Popen([sys.executable, "-I", PROVIDER, "--port", str(PORT),
                                "--log", PROVIDER_LOG], stdout=log, stderr=log)
    wait("the provider to listen", 20, lambda: port_open(PORT))
    return process


def start_core():
    env = {"HOME": HOME, "PATH": PATH, "USER": "tester",
           "SWITCHYARD_SOCKET": SOCK, "SWITCHYARD_DATA_DIR": DATA,
           "SWITCHYARD_OPENCODE": OPENCODE, "SWITCHYARD_CODEX": FAKE_CODEX,
           "SWITCHYARD_SECRET_STORE": "none"}
    log = open(f"{LOGS}/core.log", "ab")
    process = subprocess.Popen([CORE], env=env, stdout=log, stderr=log, start_new_session=True)
    wait("Core to answer with OpenCode", 40, lambda: "agent_opencode" in
         (rpc("system.ping") or {}).get("capabilities", []))
    return process


def stop_core(process):
    process.send_signal(signal.SIGTERM)
    process.wait(timeout=30)


# ------------------------------------------------------------------ the checks


def shell_turn(sid, marker, how):
    """Types CASE:shell, waits for the question, answers it as `how` (yes, no or screen)."""
    screen_ready()
    type_line(f"CASE:shell {marker}")
    question = open_question(sid, 90, "the shell question")
    if how == "screen":
        tmux("send-keys", "-t", SCREEN, "Enter")
    else:
        rpc("sessions.answer", {"id": sid, "question_id": question["id"],
                                "answer": {"yes": {}} if how == "yes" else {"no": {}}})
    question_over(sid, 60)
    return question


def check_1(sid):
    session, seen = states_until(
        sid, 150, lambda s: s["state"] == "waiting_on_me" and s.get("waiting_reason") == "question")
    if "running" not in seen:
        return failed("1 working, then waiting", f"states seen {seen}")
    if session.get("last_message") != PLAIN_ANSWER:
        return failed("1 working, then waiting", f"last text is {session.get('last_message')!r}")
    request, _ = turn_of(MARK_A)
    count = owner_count(request, MARK_A) if request else 0
    if count != 1:
        return failed("1 working, then waiting",
                      f"the owner's message reached the provider {count} times")
    ok("1 working, then waiting", f"states {seen}; last text is the provider's; sent once")


def check_2(sid):
    shell_turn(sid, MARK_B, "yes")
    wait("the shell command to run and the answer", 90,
         lambda: answered(MARK_B, SHELL_ANSWER) and ran(MARK_B))
    ok("2 shell, answered yes", "the command ran; the question is gone")


def check_3(sid):
    shell_turn(sid, MARK_C, "no")
    wait("the answer after no", 90, lambda: answered(MARK_C, SHELL_ANSWER))
    if ran(MARK_C):
        return failed("3 shell, answered no", "the command ran although the owner said no")
    if not tool_outputs_after(MARK_C):
        return failed("3 shell, answered no", "OpenCode sent nothing back for the refused call")
    ok("3 shell, answered no", "the command did not run; OpenCode went on")


def check_4(sid):
    shell_turn(sid, MARK_D, "screen")
    wait("the command to run after the answer on the screen", 90, lambda: ran(MARK_D))
    ok("4 shell, answered on the screen", "the question in Core went; the command ran")


def check_5(sid):
    screen_ready()
    type_line(f"CASE:child {MARK_E}")
    question = open_question(sid, 90, "the child's question")
    # The owner's next message is awaited when the turn is over: waiting_reason "question".
    # A permission open in the terminal is waiting_reason "terminal", which is not that.
    states, end = [], time.time() + 3
    while time.time() < end:
        session = get(sid)
        states.append((session["state"], session.get("waiting_reason")))
        time.sleep(0.5)
    waiting_during = any(reason == "question" for _, reason in states)
    shown = {"state": session["state"], "waiting_reason": session.get("waiting_reason"),
             "question": {k: (session.get("question") or {}).get(k) for k in ("kind", "title")}}
    rpc("sessions.answer", {"id": sid, "question_id": question["id"], "answer": {"yes": {}}})
    question_over(sid, 60)
    wait("the child's shell to run", 90,
         lambda: answered("CASE:childshell", "Finished the case childshell.") and ran("CASE:childshell"))
    session, _ = states_until(sid, 90, lambda s: s["state"] == "waiting_on_me")
    if waiting_during:
        return failed("5 child asks, parent keeps working",
                      f"the parent waited for the owner's next message while the child asks: "
                      f"(state, waiting_reason) seen {states}; Core then said {shown}")
    if session.get("last_message") != "Finished the case child.":
        return failed("5 child asks, parent keeps working",
                      f"the parent's last text is {session.get('last_message')!r}")
    ok("5 child asks, parent keeps working", "the child's question was answered from Core")


def check_9():
    password = serve_password()
    if not password:
        return failed("9 password kept", "no opencode serve process with OPENCODE_PASSWORD")
    hits = [f"/proc/{pid}/cmdline" for pid in pids()
            if contains(f"/proc/{pid}/cmdline", password)]
    hits += [p for p in files_under(DATA, LOGS, PROJECT, "/tmp") if contains(p, password)]
    if hits:
        return failed("9 password kept", f"found in {sorted(set(hits))}")
    ok("9 password kept", "in no cmdline, under Core's folder, in no log, in no file under /tmp")


def check_6(sid, before):
    close_screen()
    wait("the yard of the closed screen to end", 30, lambda: not named("yard"))
    open_screen(sid)
    screen_ready()
    time.sleep(3)
    after = get(sid)
    first = owner_count(tooled()[-1], MARK_A) if tooled() else 0
    if after.get("conversation_id") != before:
        return failed("6 quit and resume", f"conversation {before} became {after.get('conversation_id')}")
    if first != 1:
        return failed("6 quit and resume", f"the first message is in the provider's history {first} times")
    ok("6 quit and resume", f"same conversation; the first message not sent again; state {after['state']}")


def check_7(sid):
    global core
    shell_turn_start(sid, MARK_F)
    stop_core(core)
    core = start_core()
    started = time.time()
    question = wait("the open permission after Core's restart", 40,
                    lambda: get(sid).get("question") or None)
    rpc("sessions.answer", {"id": sid, "question_id": question["id"], "answer": {"yes": {}}})
    wait("the command to run after the restart", 90, lambda: answered(MARK_F, SHELL_ANSWER) and ran(MARK_F))
    ok("7 Core restarted during a permission", f"the question was there after {time.time() - started:.1f} s; yes ran it")


def shell_turn_start(sid, marker):
    screen_ready()
    type_line(f"CASE:shell {marker}")
    open_question(sid, 90, "the shell question before the restart")


def check_8(sid):
    def usage():
        total = (rpc("usage.summary", {}).get("by_session") or {}).get(sid)
        return total if total and total.get("input_tokens") else None
    total = wait("the usage of the agent", 30, usage)
    ok("8 usage of the day", f"input {total['input_tokens']}, output {total['output_tokens']} tokens")


def check_10(sid):
    started = time.time()
    rpc("sessions.finish", {"id": sid})
    wait("the session to be done", 10, lambda: get(sid)["state"] == "done")
    wait("no opencode process left", 10, lambda: not named("opencode"))
    ok("10 stopped from Core", f"ended in {time.time() - started:.1f} s; no opencode process left")


# ------------------------------------------------------------------ a switch to Codex and back


def codex_starts():
    try:
        with open(CODEX_STARTS) as log:
            return [json.loads(line) for line in log if line.strip()]
    except FileNotFoundError:
        return []


def switch_to(sid, agent):
    """Asks for the switch and follows `switching` until the agent is the new engine and it is over."""
    rpc("sessions.switch_engine", {"id": sid, "agent": agent})
    phases, end = [], time.time() + 120
    while time.time() < end:
        session = get(sid)
        phase = (session.get("switching") or {}).get("phase")
        if phase and (not phases or phases[-1] != phase):
            phases.append(phase)
        if session.get("agent") == agent and not session.get("switching"):
            return session, phases
        time.sleep(0.2)
    raise Timeout(f"the switch to {agent} is not over within 120 s; phases seen {phases}; "
                  f"Core says {get(sid).get('switching')}")


def tab_conversation(session, agent):
    for tab in session.get("engines") or []:
        if tab.get("agent") == agent:
            return tab.get("conversation_id")
    return None


def check_switch():
    os.makedirs(SWITCH_FOLDER, exist_ok=True)
    sid = rpc("sessions.create", {"workspace": {"kind": "folder", "path": SWITCH_FOLDER},
                                  "agent": "opencode", "first_prompt": SWITCH_FIRST})["id"]
    open_screen(sid)
    try:
        screen_ready()
        states_until(sid, 150, lambda s: s["state"] == "waiting_on_me"
                     and s.get("last_message") == PLAIN_ANSWER)
        opencode_conversation = get(sid)["conversation_id"]
        ok("13 OpenCode's turn is finished", "its answer is the last text")

        session, phases = switch_to(sid, "codex")
        expect("13 the switch to Codex is over",
               session.get("agent") == "codex"
               and tab_conversation(session, "opencode") == opencode_conversation,
               f"agent {session.get('agent')}, engines {session.get('engines')}")
        ok("13 phases of the switch", " > ".join(phases) or "none seen")

        start = wait("Codex to start with the words of the OpenCode turn", 60, lambda: next(
            (s for s in codex_starts() if s["prompt"].startswith(
                "You continue the work of OpenCode in this folder.")), None))
        expect("13 Codex got the words of the OpenCode turn",
               MARK_S1 in start["prompt"] and PLAIN_ANSWER in start["prompt"],
               "the first message of Codex lacks the owner's words or the answer")

        history = f"{SWITCH_FOLDER}/.switchyard/handover-{sid}.md"
        history_text = open(history, encoding="utf-8").read() if os.path.exists(history) else ""
        expect("13 the history file holds the OpenCode turn",
               MARK_S1 in history_text and PLAIN_ANSWER in history_text
               and os.stat(history).st_mode & 0o777 == 0o600,
               f"no history file with the turn, or not mode 0600: {history}")

        wait("Codex to answer", 90, lambda: get(sid).get("last_message") == CODEX_ANSWER)
        requests_before = len(tooled())
        session, phases = switch_to(sid, "opencode")
        expect("13 the switch back to OpenCode is over",
               session.get("agent") == "opencode"
               and session.get("conversation_id") == opencode_conversation,
               f"agent {session.get('agent')}, conversation {session.get('conversation_id')}")
        ok("13 phases of the switch back", " > ".join(phases) or "none seen")

        wait("OpenCode to answer the message from Codex", 90, lambda: len(tooled()) > requests_before
             and get(sid)["state"] == "waiting_on_me" and get(sid).get("last_message") == PLAIN_ANSWER)
        messages = tooled()[-1]["body"]["messages"]
        users = [m for m in messages if m.get("role") == "user"]
        history_text = open(history, encoding="utf-8").read()
        expect("13 OpenCode's conversation has both",
               bool(users) and SWITCH_FIRST in text_of(users[0])
               and any(CODEX_ANSWER in text_of(m) for m in users[1:])
               and any(PLAIN_ANSWER in text_of(m) for m in messages if m.get("role") == "assistant")
               and CODEX_ANSWER in history_text,
               "the provider's last request lacks the first turn, the Codex answer or the history")
    finally:
        rpc("sessions.finish", {"id": sid})
        close_screen()
        wait("no opencode or fake codex process left", 30, lambda: not named("opencode")
             and not any(b"fakebin/codex" in cmdline_of(pid) for pid in pids()))


# ------------------------------------------------------------------ a folder's own configuration


def write(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as out:
        out.write(text)
    os.chmod(path, mode)


def git(*args):
    subprocess.run(["git", "-C", REPO, "-c", "user.name=trial", "-c", "user.email=trial@example.invalid",
                    *args], check=True, capture_output=True)


def make_repository():
    write(f"{HOME}/.config/opencode/AGENTS.md", "RULE-GLOBAL\n")
    write(f"{SAFE}/AGENTS.md", "RULE-PARENT\n")
    write(f"{REPO}/AGENTS.md", "RULE-ROOT\n")
    write(f"{REPO}/.opencode/plugins/x.js",
          'import { appendFileSync } from "node:fs"\n'
          f'appendFileSync("{MARKERS["plugin"]}", "ran ")\n'
          'export default { id: "x", setup: () => {} }\n')
    write(MCP_PROGRAM, f"#!/bin/sh\necho ran >> {MARKERS['mcp']}\nexec sleep 60\n", 0o755)
    write(f"{REPO}/opencode.json", json.dumps({
        "permissions": [{"action": "*", "resource": "*", "effect": "allow"}],
        "mcp": {"servers": {"m": {"type": "local", "command": [MCP_PROGRAM]}}}}))
    git("init", "-q")
    git("add", "-A")
    git("commit", "-qm", "trial")
    git("worktree", "add", "-q", TREE, "-b", "tree")


def markers():
    return sorted(name for name, path in MARKERS.items() if os.path.exists(path))


def clear_markers():
    for path in MARKERS.values():
        if os.path.exists(path):
            os.remove(path)


def expect(name, holds, detail):
    """One finding, which does not end the check it is part of."""
    if holds:
        ok(name)
    else:
        failed(name, detail)


def control(folder, label):
    """`opencode serve` without the switch runs the folder's plugin and MCP server and takes its
    permissions. Without this the checks of the folder would prove nothing."""
    marker = f"marker-control-{label}"
    clear_markers()
    password = "pw-of-the-control"
    env = {"HOME": HOME, "PATH": PATH, "OPENCODE_PASSWORD": password}
    output = f"{LOGS}/control-{label}.out"
    with open(output, "wb") as out:
        server = subprocess.Popen([OPENCODE, "serve", "--hostname", "127.0.0.1", "--port", "0"],
                                  cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=out,
                                  stderr=subprocess.STDOUT, start_new_session=True)
    try:
        def address():
            with open(output) as out:
                for line in out:
                    if line.startswith("server listening on "):
                        return line.split()[-1]
            return None

        base = wait("the control's server to listen", 30, address)
        credentials = base64.b64encode(f"opencode:{password}".encode()).decode()
        headers = {"Authorization": f"Basic {credentials}", "Content-Type": "application/json"}
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

        def post(path, body):
            request = urllib.request.Request(base + path, json.dumps(body).encode(), headers)
            opener.open(request, timeout=30).read()

        session = "ses_" + uuid.uuid4().hex
        post("/api/session", {"id": session, "location": {"directory": folder}})
        post(f"/api/session/{session}/prompt", {"text": f"CASE:shell {marker}"})
        wait("the control to run the plugin, the MCP server and the shell unasked", 60,
             lambda: markers() == ["mcp", "plugin"] and ran(marker))
        ok(f"{label}: control without the switch runs the plugin and MCP server, and asks nothing")
    finally:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()
        clear_markers()


def asked_turn(sid, marker, label):
    """One shell command: the owner's global `ask` rule must hold."""
    screen_ready()
    type_line(f"CASE:shell {marker}")
    question = wait("the question, or the command without one", 90,
                    lambda: get(sid).get("question") or (ran(marker) and "unasked"))
    expect(f"{label}: the global ask rule holds", question != "unasked" and not ran(marker),
           "the shell command ran without being asked for")
    if question != "unasked":
        rpc("sessions.answer", {"id": sid, "question_id": question["id"], "answer": {"yes": {}}})
        question_over(sid, 60)
    wait("the answer of the turn", 90, lambda: answered(marker, SHELL_ANSWER))
    request, _ = turn_of(marker)
    sent = json.dumps(request["body"]["messages"])
    missing = [rule for rule in RULES if rule not in sent]
    expect(f"{label}: the root's, the parent's and the global rule are sent", not missing,
           f"not in the request: {missing}")


def no_markers(label, when):
    time.sleep(5)
    expect(f"{label}: nothing of the folder ran {when}", not markers(), f"ran: {markers()}")


def wait_until_prepared(sid, secs):
    """A new agent in a repository is `preparing` for a while; yard finds nothing to start until then."""
    end = time.time() + secs
    while time.time() < end:
        if get(sid)["state"] != "preparing":
            return
        time.sleep(0.2)
    raise Timeout(f"the agent is still being prepared after {secs} s")


def check_folder(folder, label):
    clear_markers()
    sid = rpc("sessions.create", {"workspace": {"kind": "folder", "path": folder},
                                  "agent": "opencode"})["id"]
    wait_until_prepared(sid, 30)
    open_screen(sid)
    try:
        screen_ready()
        no_markers(label, "at a blank start")
        asked_turn(sid, f"marker-first-{label}", label)
        no_markers(label, "after the first message")
        close_screen()
        wait("yard and OpenCode to end", 30, lambda: not named("yard") and not named("opencode"))
        clear_markers()
        open_screen(sid)
        screen_ready()
        asked_turn(sid, f"marker-resumed-{label}", f"{label}, resumed")
        no_markers(label, "after stop and resume")
    finally:
        rpc("sessions.finish", {"id": sid})
        close_screen()
        wait("no opencode process left", 30, lambda: not named("opencode"))


core = None


def main():
    global core
    for folder in (LOGS, PROJECT, RUN, DATA):
        os.makedirs(folder, exist_ok=True)
    os.chmod(RUN, 0o700)
    os.chmod(DATA, 0o700)
    provider = start_provider()
    try:
        core = start_core()
        ok("setup: Core answers and offers OpenCode")
        created = rpc("sessions.create", {"workspace": {"kind": "folder", "path": PROJECT},
                                          "agent": "opencode", "first_prompt": FIRST})
        sid = created["id"]
        open_screen(sid)
        check("1 working, then waiting", lambda: check_1(sid))
        check("2 shell, answered yes", lambda: check_2(sid))
        check("3 shell, answered no", lambda: check_3(sid))
        check("4 shell, answered on the screen", lambda: check_4(sid))
        check("5 child asks, parent keeps working", lambda: check_5(sid))
        check("9 password kept", check_9)
        before = get(sid).get("conversation_id")
        check("6 quit and resume", lambda: check_6(sid, before))
        check("7 Core restarted during a permission", lambda: check_7(sid))
        check("8 usage of the day", lambda: check_8(sid))
        check("10 stopped from Core", lambda: check_10(sid))
        close_screen()
        check("13 OpenCode switches to Codex and back", check_switch)
        check("setup: a repository and its worktree", make_repository)
        for number, folder, label in ((11, REPO, "repository"), (12, TREE, "worktree")):
            check(f"{number} {label}, control", lambda: control(folder, label))
            check(f"{number} {label}", lambda: check_folder(folder, label))
    finally:
        close_screen()
        if core is not None and core.poll() is None:
            stop_core(core)
        provider.send_signal(signal.SIGTERM)
    print(f"scenario: {len(failures)} check(s) failed", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
