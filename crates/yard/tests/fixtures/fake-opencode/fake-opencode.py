#!/usr/bin/env python3
"""Stands in for OpenCode 2.6.7 in the tests of `yard run`: its server (`serve`) and its screen.

What it does and its switches: README beside this file. Standard library only, Python 3.9.
"""

import base64
import json
import os
import queue
import signal
import socketserver
import subprocess
import sys
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

RECORDINGS = Path(__file__).resolve().parent.parent / "opencode"
ENDS = {
    "session.execution.succeeded": "succeeded",
    "session.execution.failed": "failed",
    "session.execution.interrupted": "interrupted",
}
CUT = object()
# The names that the real 2.6.7 takes in `types`; any other, `server.connected` too, is refused.
KNOWN_TYPES = {
    "session.created",
    "session.execution.started",
    "session.execution.succeeded",
    "session.execution.failed",
    "session.execution.interrupted",
    "session.tool.input.started",
    "session.tool.called",
    "session.tool.success",
    "session.tool.failed",
    "session.text.ended",
    "session.step.started",
    "session.usage.updated",
    "permission.asked",
    "permission.replied",
    "form.created",
    "form.replied",
    "form.cancelled",
}


def switch(name):
    return os.environ.get("FAKE_OPENCODE_" + name, "")


def record(file, value):
    directory = switch("RECORD")
    if directory:
        with open(os.path.join(directory, file), "a") as out:
            out.write(json.dumps(value) + "\n")


def on_sigterm(face):
    """Writes down that it came, then ends by it as OpenCode does: no last word."""

    def handle(*_):
        record("signals.jsonl", {"face": face, "pid": os.getpid(), "at": time.time()})
        if switch("IGNORE_TERM") not in (face, "both"):
            signal.signal(signal.SIGTERM, signal.SIG_DFL)
            os.kill(os.getpid(), signal.SIGTERM)

    signal.signal(signal.SIGTERM, handle)


def parsed(line):
    """The event of a line as (event, its data), empty where it is not an object."""
    try:
        event = json.loads(line)
    except ValueError:
        event = None
    event = event if isinstance(event, dict) else {}
    data = event.get("data")
    return event, data if isinstance(data, dict) else {}


def asked_id(event, data):
    """The id that an answer is awaited for after this event, if any."""
    if event.get("type") == "permission.asked":
        return data.get("id")
    if event.get("type") == "form.created":
        return (data.get("form") or {}).get("id")
    return None


def started(face):
    signal.setitimer(signal.ITIMER_REAL, float(switch("MAX_AGE") or 120))  # no test leaves it behind
    record(
        "processes.jsonl",
        {"face": face, "pid": os.getpid(), "at": time.time(), "argv": sys.argv[1:], "env": dict(os.environ)},
    )
    on_sigterm(face)


def value_of(flag):
    args = sys.argv[1:]
    for index, arg in enumerate(args):
        if arg == flag and index + 1 < len(args):
            return args[index + 1]
        if arg.startswith(flag + "="):
            return arg[len(flag) + 1 :]
    return None


def basic():
    pair = "opencode:" + os.environ.get("OPENCODE_PASSWORD", "")
    return "Basic " + base64.b64encode(pair.encode()).decode()


def page(messages, query):
    """One page of a message list as 2.6.7 gives it: `order` is sent with the first page only, the
    cursor carries it on. The last page still has a cursor; the one after it is empty. With
    FAKE_OPENCODE_REPEAT_CURSOR the next cursor is always the one that was asked for."""
    cursor = query.get("cursor", [None])[0]
    if cursor is None:
        order, start = query.get("order", ["asc"])[0], 0
    else:
        order, _, offset = cursor.partition(":")
        start = int(offset)
    limit = int(query.get("limit", ["50"])[0])
    listed = list(reversed(messages)) if order == "desc" else list(messages)
    following = "%s:%d" % (order, start + limit)
    if switch("REPEAT_CURSOR"):
        following = cursor or "%s:0" % order
    return {
        "data": listed[start : start + limit],
        "cursor": {
            "previous": "%s:%d" % (order, max(0, start - limit)) if start > 0 else None,
            "next": following,
        },
    }


def now():
    return int(time.time() * 1000)


class Recording:
    """A case cut into turns, one for each prompt: a turn begins where the user's message is taken."""

    def __init__(self, case):
        self.turns, self.created, self.root = [], None, None
        self.answered = set()  # ids that the recording later says were answered
        self.decisions = {}  # id of a permission request -> the reply that was recorded
        if not case:
            return
        path = Path(case) if "/" in case else RECORDINGS / (case + ".jsonl")
        events = []
        for line in path.read_text().splitlines():
            event, data = parsed(line)
            # the trial's own notes have no type; a test's own broken line is sent as it is
            if event.get("type") != "server.connected" and not ("trial" in event and "type" not in event):
                events.append((line, event, data))
        for line, event, data in events:
            if self.root is None and "sessionID" in data and "parentID" not in data:
                self.root = data["sessionID"]
            kind = event.get("type")
            if kind == "permission.replied":
                self.answered.add(data.get("requestID"))
                self.decisions[data.get("requestID")] = data.get("reply")
            if kind in ("form.replied", "form.cancelled"):
                self.answered.add(data.get("id"))
        self.answered.discard(None)
        turn, prompted = [], False
        for line, event, data in events:
            kind = event.get("type")
            ours = data.get("sessionID") == self.root
            if kind == "session.created" and ours and self.created is None:
                self.created = line
                continue
            if kind == "session.inbox.enqueued" and ours and (data.get("item") or {}).get("type") == "user":
                if prompted:
                    self.turns.append(turn)
                    turn = []
                prompted = True
            turn.append(line)
        if turn:
            self.turns.append(turn)


class Endings:
    """How `permission_api` goes on after each kind of answer: allowed, refused without a message
    (the turn ends interrupted) and refused with one (the turn goes on)."""

    def __init__(self):
        turns = Recording("permission_api").turns
        self.by_kind = {}
        for kind, turn in zip(("allowed", "bare", "said"), turns):
            events = [parsed(line) for line in turn]
            at = next(i for i, (e, _) in enumerate(events) if e.get("type") == "permission.replied")
            asked = next(d for e, d in events if e.get("type") == "permission.asked")
            self.by_kind[kind] = (asked, turn[at:])

    def after(self, kind, asked, message):
        """The ending, told of the request `asked` in place of the recorded one."""
        then, lines = self.by_kind[kind]
        names = [(then["id"], asked["id"]), (then["sessionID"], asked.get("sessionID"))]
        for key in ("id", "messageID"):
            names.append((then["source"][key], (asked.get("source") or {}).get(key)))
        ending = []
        for line in lines:
            for old, new in names:
                if new:
                    line = line.replace(old, new)
            event, data = parsed(line)
            if message and event.get("type") == "session.tool.failed":
                data["error"]["message"] = message
                line = json.dumps(event)
            ending.append(line)
        return ending


class State:
    """What the server knows, taken from the events it has sent, listened to or not."""

    def __init__(self):
        self.cond = threading.Condition()
        self.recording = Recording(switch("CASE"))
        self.sessions, self.messages = {}, {}  # kept across servers, as the database keeps them
        self.inbox = {}  # session -> messages that were taken and whose turn has not begun
        self.lists_refused = False
        self.permission_failures = int(switch("PERMISSION_FAILS") or 0)
        if switch("RECORD"):
            try:
                kept = json.loads((Path(switch("RECORD")) / "db.json").read_text())
                self.sessions, self.messages = kept["sessions"], kept["messages"]
                self.inbox = kept["inbox"]
            except FileNotFoundError:
                pass
        self.active = set()
        self.open = {}  # id of a permission request or form -> (session, "permission"|"form", it)
        self.replied = {}  # id -> (decision, message) posted, or None when answered on the screen
        self.endings = Endings()
        self.streams = []  # (queue, types)
        self.ours = None  # the id that stands for the recording's root session
        self.turns = queue.Queue()
        self.next_turn = 0
        self.sent = 0
        self.cut_done, self.down_until = False, 0.0
        self.asked_many = False  # FAKE_OPENCODE_REQUESTS is sent once, after the first prompt

    def keep(self):
        if switch("RECORD"):
            path = Path(switch("RECORD")) / "db.json"
            temporary = path.with_suffix(".tmp")
            kept = {"sessions": self.sessions, "messages": self.messages, "inbox": self.inbox}
            temporary.write_text(json.dumps(kept))
            temporary.replace(path)

    def session(self, sid, **more):
        if sid not in self.sessions:
            self.sessions[sid] = {
                "id": sid,
                "cost": 0,
                "tokens": {"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 0}},
                "time": {"created": now(), "updated": now()},
                "location": {"directory": os.getcwd()},
            }
        self.sessions[sid].update(more)
        return self.sessions[sid]

    def apply(self, event, data):
        """Takes what one event says. One that lacks a field changes nothing."""
        kind, sid = event.get("type"), data.get("sessionID")
        if str(kind).startswith("session.") and not isinstance(sid, str):
            return
        if kind == "session.created":
            more = {k: data[k] for k in ("parentID", "title", "agent", "location") if k in data}
            self.session(sid, **more)
        elif kind == "session.execution.started":
            self.active.add(sid)
            self.session(sid)["time"]["busy"] = now()
            self.sessions[sid].pop("outcome", None)
        elif kind in ENDS:
            self.active.discard(sid)
            self.session(sid, outcome=ENDS[kind])["time"]["idle"] = now()
            self.open = {k: v for k, v in self.open.items() if v[0] != sid}
        elif kind == "session.usage.updated":
            self.session(sid, cost=data.get("cost", 0), tokens=data.get("tokens", {}))
        elif kind == "session.step.started":
            self.messages.setdefault(sid, []).append(
                {"id": data.get("assistantMessageID"), "type": "assistant", "model": data.get("model")}
            )
        elif kind == "permission.asked":
            self.open[data["id"]] = (sid, "permission", data)
        elif kind == "form.created":
            form = data["form"]
            self.open[form["id"]] = (form["sessionID"], "form", form)
        elif kind == "permission.replied":
            self.open.pop(data["requestID"], None)
        elif kind in ("form.replied", "form.cancelled"):
            self.open.pop(data["id"], None)
        self.keep()

    def send(self, line):
        """Takes one event into the state and gives it to whoever listens. Call with `cond`."""
        event, data = parsed(line)
        posted = self.replied.get(data.get("requestID")) if event.get("type") == "permission.replied" else None
        if posted:
            data["reply"] = posted[0]
            line = json.dumps(event)
        try:
            self.apply(event, data)
        except (KeyError, TypeError, AttributeError):
            pass  # sent all the same: what a reader does with it is what a test asks
        for stream in list(self.streams):
            events, types = stream
            if types and event.get("type") is not None and event["type"] not in types:
                continue
            events.put(line)

    def rewritten(self, line):
        root = self.recording.root
        return line.replace(root, self.ours) if root and self.ours else line

    def play(self):
        """The thread that sends a turn for each prompt, and stops where an answer is awaited."""
        while True:
            self.turns.get()
            if self.next_turn >= len(self.recording.turns):
                continue
            turn = self.recording.turns[self.next_turn]
            self.next_turn += 1
            rest = list(turn)
            while rest:
                time.sleep(float(switch("STEP") or 0))
                line = self.rewritten(rest.pop(0))
                with self.cond:
                    self.send(line)
                    self.sent += 1
                    if switch("EXIT_AFTER") and self.sent >= int(switch("EXIT_AFTER")):
                        break
                    event, data = parsed(line)
                    asked = asked_id(event, data)
                    if asked in self.recording.answered:
                        self.cond.wait_for(lambda: asked in self.replied)
                        rest = self.goes_on(data, rest)
            if switch("EXIT_AFTER") and self.sent >= int(switch("EXIT_AFTER")):
                time.sleep(0.3)  # what was sent leaves first
                os._exit(1)

    def goes_on(self, asked, rest):
        """What follows an answer: the recorded rest, unless what was posted leads elsewhere."""
        posted = self.replied.get(asked.get("id"))
        if not posted:
            return rest
        decision, message = posted
        if decision == "reject":
            kind = "said" if message else "bare"
        elif self.recording.decisions.get(asked["id"]) == "reject":
            kind = "allowed"
        else:
            return rest
        sid = asked.get("sessionID")
        others = [line for line in rest if parsed(self.rewritten(line))[1].get("sessionID") != sid]
        return self.endings.after(kind, asked, message) + others

    def prompt(self, sid, text):
        with self.cond:
            self.ours = self.ours or sid
            self.messages.setdefault(sid, []).append(
                {"id": "msg_" + os.urandom(8).hex(), "type": "user", "text": text}
            )
            self.keep()
            if switch("REQUESTS") and not self.asked_many:
                self.asked_many = True
                for n in range(1, int(switch("REQUESTS")) + 1):
                    request = {"id": "per_%d" % n, "sessionID": sid, "action": "shell", "resources": ["per_%d" % n]}
                    self.send(json.dumps({"id": "evt", "type": "permission.asked", "data": request}))
        self.turns.put(None)


class NoAnswer(Exception):
    """The connection is closed and nothing is said."""


def error(tag, message):
    return {"_tag": tag, "message": message}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    state = None

    def log_message(self, *_):
        pass

    def answer(self, status, value=None):
        body = b"" if value is None else json.dumps(value).encode()
        record(
            "requests.jsonl",
            {"method": self.command, "path": self.path, "body": self.body, "status": status, "at": time.time()},
        )
        self.send_response(status)
        if status != 204:
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def handle_any(self):
        self.body = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode()
        url = urlsplit(self.path)
        if switch("401") or self.headers.get("Authorization") != basic():
            return self.answer(401, error("UnauthorizedError", "Unauthorized"))
        try:
            body = json.loads(self.body or "{}")
        except ValueError:
            return self.answer(400, error("InvalidRequestError", "not JSON"))
        parts = url.path.strip("/").split("/")
        query = parse_qs(url.query)
        if self.command == "GET" and parts == ["api", "event"]:
            types = set(query.get("types", []))
            if not types <= KNOWN_TYPES:
                return self.answer(400, error("InvalidRequestError", "unknown event type"))
            return self.events(types)
        if parts[-1:] == ["prompt"]:
            time.sleep(float(switch("PROMPT_DELAY") or 0))
        try:
            with self.state.cond:
                status, value = self.route(parts, query, body)
                self.state.cond.notify_all()
        except NoAnswer:
            record(
                "requests.jsonl",
                {"method": self.command, "path": self.path, "body": self.body, "status": 0, "at": time.time()},
            )
            self.close_connection = True
            return
        self.answer(status, value)

    do_GET = do_POST = do_DELETE = handle_any

    def route(self, parts, query, body):
        state, method = self.state, self.command
        if parts == ["stand-in", "screen"] and method == "POST":
            if body["do"] == "prompt":
                state.prompt(body["sessionID"], "typed on the screen")
            else:
                for request in state.open:
                    state.replied.setdefault(request, None)
            return 204, None
        if parts == ["api", "info"]:
            return 200, {"version": "2.6.7"}
        if parts == ["api", "session", "active"]:
            return 200, {"data": {sid: {"type": "running"} for sid in state.active}}
        if parts == ["api", "session"] and method == "POST":
            sid = body.get("id") or "ses_" + os.urandom(16).hex()
            if not sid.startswith("ses"):
                return 400, error("InvalidRequestError", 'Expected a string starting with "ses"\n  at ["id"]')
            state.ours = state.ours or sid
            if sid not in state.sessions:
                if state.recording.created and sid == state.ours:
                    state.send(state.rewritten(state.recording.created))
                state.session(sid)
                state.keep()
            return 200, {"data": state.sessions[sid]}
        if parts == ["api", "session"]:
            parent = query.get("parentID", [None])[0]
            found = [s for s in state.sessions.values() if parent is None or s.get("parentID") == parent]
            return 200, {"data": found}
        if parts[:2] != ["api", "session"] or len(parts) < 3:
            return 404, error("NotFoundError", "not served by the stand-in")
        sid, rest = parts[2], parts[3:]
        if sid not in state.sessions:
            return 404, {**error("SessionNotFoundError", "Session not found: " + sid), "sessionID": sid}
        if not rest and method == "GET":
            return 200, {"data": state.sessions[sid]}
        if rest in (["message"], ["inbox"]) and method == "GET":
            if state.lists_refused:
                return 500, error("UnknownError", "the database is busy")
            if rest == ["message"]:
                return 200, page(state.messages.get(sid, []), query)
            return 200, {"data": state.inbox.get(sid, [])}
        if rest == ["prompt"] and method == "POST":
            if not isinstance(body.get("text"), str):
                return 400, error("InvalidRequestError", 'Missing key\n  at ["text"]')
            how = switch("PROMPT")
            if how == "not_begun":
                entry = {"id": "msg_" + os.urandom(8).hex(), "payload": {"text": body["text"]}}
                state.inbox.setdefault(sid, []).append(entry)
                state.keep()
            elif how == "lists_refused":
                state.lists_refused = True
            elif how != "lost":
                state.prompt(sid, body["text"])
            if how:
                raise NoAnswer()
            return 200, {"data": {}}
        if rest == ["permission"] and method == "GET" and state.permission_failures > 0:
            state.permission_failures -= 1
            return 500, error("UnknownError", "the database is busy")
        if rest in (["permission"], ["form"]) and method == "GET":
            return 200, {"data": [v[2] for v in state.open.values() if v[:2] == (sid, rest[0])]}
        if len(rest) == 3 and rest[0] == "permission" and rest[2] == "reply" and method == "POST":
            request = rest[1]
            if body.get("decision") not in ("once", "always", "reject"):
                return 400, error("InvalidRequestError", 'Missing key\n  at ["decision"]')
            if state.open.get(request, (None, None))[:2] != (sid, "permission"):
                return 404, error("PermissionNotFoundError", "Permission request not found: " + request)
            del state.open[request]
            state.replied[request] = (body["decision"], body.get("message"))
            return 204, None
        return 404, error("NotFoundError", "not served by the stand-in")

    def events(self, types):
        state = self.state
        events = queue.Queue()
        with state.cond:
            down = time.time() < state.down_until
            if not down:
                state.streams.append((events, types))
        if down:
            return self.answer(503, error("ServiceUnavailableError", "the stream is down"))
        record("requests.jsonl", {"method": "GET", "path": self.path, "body": "", "status": 200, "at": time.time()})
        self.close_connection = True
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        connected = {"id": "evt_connected", "type": "server.connected", "data": {"stream": os.urandom(8).hex()}}
        sent = 0
        try:
            line = json.dumps(connected)
            while True:
                chunk = ("data: " + line + "\n\n").encode()
                self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
                with state.cond:
                    if switch("CUT_AFTER") and not state.cut_done and sent >= int(switch("CUT_AFTER")):
                        state.cut_done = True
                        state.down_until = time.time() + float(switch("STREAM_DOWN") or 0)
                        return
                line = events.get()
                sent += 1
        except OSError:
            pass
        finally:
            with state.cond:
                state.streams.remove((events, types))


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def server_bind(self):
        socketserver.TCPServer.server_bind(self)  # without the name lookup, which can be slow
        self.server_name, self.server_port = self.server_address[:2]

    def handle_error(self, request, client_address):
        pass


def start_child(kind):
    """A process of the server's group, as a command of the agent's tools is one of OpenCode's."""
    deaf = (lambda: signal.signal(signal.SIGTERM, signal.SIG_IGN)) if kind == "deaf" else None
    child = subprocess.Popen(
        [sys.executable, "-c", "import time; time.sleep(%f)" % float(switch("MAX_AGE") or 120)],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        preexec_fn=deaf,
    )
    record("processes.jsonl", {"face": "child", "pid": child.pid, "at": time.time()})


def start_apart(pid_file):
    """A program in a session of its own, with an empty environment, that nobody waits for."""
    helper = subprocess.Popen(
        ["/bin/sleep", str(int(float(switch("MAX_AGE") or 120)))],
        env={},
        start_new_session=True,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    Path(pid_file + ".tmp").write_text(str(helper.pid))
    os.replace(pid_file + ".tmp", pid_file)


def serve():
    started("serve")
    if (value_of("--hostname") or "127.0.0.1") != "127.0.0.1":
        sys.exit("fake-opencode: only 127.0.0.1 is served")
    if switch("FIRST_START_FAILS"):
        if not switch("RECORD"):
            sys.exit("fake-opencode: FAKE_OPENCODE_FIRST_START_FAILS needs FAKE_OPENCODE_RECORD")
        marker = Path(switch("RECORD")) / "first-start-failed"
        if not marker.exists():
            marker.touch()
            sys.exit("fake-opencode: database migration failed")
    while switch("NEVER_LISTENS"):
        time.sleep(3600)
    if switch("CHILD"):
        start_child(switch("CHILD"))
    if switch("DETACH"):
        start_apart(switch("DETACH"))
    time.sleep(float(switch("LISTEN_AFTER") or 0))
    Handler.state = State()
    server = Server(("127.0.0.1", int(value_of("--port") or 0)), Handler)
    threading.Thread(target=Handler.state.play, daemon=True).start()
    if switch("SAY_ERR"):
        print(switch("SAY_ERR"), file=sys.stderr, flush=True)
    said = "server listening on http://%s:%d" % server.server_address[:2]
    print(switch("SAY") or said, flush=True)
    server.serve_forever()


def screen():
    started("screen")
    if any(arg == "--prompt" or arg.startswith("--prompt=") for arg in sys.argv):
        sys.exit("fake-opencode: --prompt is never given: the message may reach another model")
    url, session = value_of("--server"), value_of("--session")
    print("fake-opencode screen", session or "", flush=True)
    for line in sys.stdin:
        word = line.strip()
        if word == "exit":
            return
        if url and word in ("prompt", "answer"):
            request = urllib.request.Request(
                url + "/stand-in/screen",
                json.dumps({"do": word, "sessionID": session}).encode(),
                {"Authorization": basic()},
            )
            # no proxy of the environment between the two
            urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=10).close()
    while True:
        signal.pause()


if __name__ == "__main__":
    serve() if sys.argv[1:2] == ["serve"] else screen()
