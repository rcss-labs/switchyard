#!/usr/bin/env python3
"""A stand-in for the model APIs of Claude Code (Messages) and Codex (Responses).

It never sees a real key and talks to nobody. The reply depends on the last user message:
  [[run: CMD]]    a tool call that runs CMD (Claude: Bash, Codex: shell)
  [[write: PATH]] a tool call that writes the file PATH (Claude: Write)
  [[plan]]        a short plan as the whole answer
  anything else   the text "ok: <what was said>"
After a tool result the reply is the text "done". Every request is appended to
$STUB_LOG (one JSON line: path, headers without secrets, body) so a test can look at it.
usage: stub_api.py [--port 8080]
"""
import json, os, re, sys, threading, time, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG = os.environ.get("STUB_LOG", "/tmp/stub.log")
LOCK = threading.Lock()
TOKENS = {"in": 11, "out": 7}
CODE_RE = re.compile(r"\[\[(run|write|plan)(?::\s*(.*?))?\]\]", re.S)


def log(path, headers, body):
    keep = {k.lower(): v for k, v in headers.items() if k.lower() in ("user-agent", "anthropic-version", "x-api-key", "authorization", "session_id", "originator")}
    for k in ("x-api-key", "authorization"):
        if k in keep:
            keep[k] = keep[k][:12] + "..."
    with LOCK, open(LOG, "a") as f:
        f.write(json.dumps({"path": path, "headers": keep, "body": body}) + "\n")


def text_of(content):
    if isinstance(content, str):
        return content
    out = []
    for part in content or []:
        if isinstance(part, dict):
            if part.get("type") in ("text", "input_text", "output_text"):
                out.append(part.get("text", ""))
    return "\n".join(out)


def decide(last_user, after_tool):
    """What the model does: ('text', s) or ('tool', kind, arg)."""
    if after_tool:
        return ("text", "done")
    m = CODE_RE.search(last_user or "")
    if m and m.group(1) == "plan":
        return ("text", "PLAN: 1. read the files. 2. change nothing yet. 3. report.")
    if m:
        return ("tool", m.group(1), (m.group(2) or "").strip())
    return ("text", "ok: " + (last_user or "")[-60:].replace("\n", " "))


# ------------------------------------------------------------------ Claude Messages API
def claude_last(body):
    msgs = body.get("messages", [])
    if not msgs:
        return "", False
    last = msgs[-1]
    c = last.get("content")
    if isinstance(c, list) and any(isinstance(p, dict) and p.get("type") == "tool_result" for p in c):
        return "", True
    # the newest user text that is not a system reminder
    texts = [text_of(m.get("content")) for m in msgs if m.get("role") == "user"]
    for t in reversed(texts):
        if t.strip() and not t.lstrip().startswith("<system-reminder"):
            return t, False
    return (texts[-1] if texts else ""), False


def claude_events(body):
    last, after_tool = claude_last(body)
    d = decide(last, after_tool)
    mid = "msg_" + uuid.uuid4().hex[:20]
    model = body.get("model", "claude-stub")
    ev = [("message_start", {"type": "message_start", "message": {"id": mid, "type": "message", "role": "assistant", "model": model, "content": [], "stop_reason": None, "stop_sequence": None, "usage": {"input_tokens": TOKENS["in"], "output_tokens": 1, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}}})]
    if d[0] == "text":
        ev += [("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
               ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": d[1]}}),
               ("content_block_stop", {"type": "content_block_stop", "index": 0}),
               ("message_delta", {"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": None}, "usage": {"output_tokens": TOKENS["out"]}}),
               ("message_stop", {"type": "message_stop"})]
        return ev, d[1]
    kind, arg = d[1], d[2]
    if kind == "run":
        name, inp = "Bash", {"command": arg, "description": "stub command"}
    else:
        name, inp = "Write", {"file_path": arg, "content": "written by the stub\n"}
    ev += [("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "toolu_" + uuid.uuid4().hex[:20], "name": name, "input": {}}}),
           ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": json.dumps(inp)}}),
           ("content_block_stop", {"type": "content_block_stop", "index": 0}),
           ("message_delta", {"type": "message_delta", "delta": {"stop_reason": "tool_use", "stop_sequence": None}, "usage": {"output_tokens": TOKENS["out"]}}),
           ("message_stop", {"type": "message_stop"})]
    return ev, None


# ------------------------------------------------------------------ Codex Responses API
def codex_last(body):
    items = body.get("input", [])
    if items and isinstance(items[-1], dict) and items[-1].get("type") in ("function_call_output", "custom_tool_call_output"):
        return "", True
    texts = []
    for it in items:
        if isinstance(it, dict) and it.get("type") == "message" and it.get("role") == "user":
            texts.append(text_of(it.get("content")))
    for t in reversed(texts):
        if t.strip() and "<environment_context>" not in t[:40] and "<user_instructions>" not in t[:40]:
            return t, False
    return (texts[-1] if texts else ""), False


def codex_events(body):
    last, after_tool = codex_last(body)
    d = decide(last, after_tool)
    rid = "resp_" + uuid.uuid4().hex[:20]
    usage = {"input_tokens": TOKENS["in"], "input_tokens_details": {"cached_tokens": 0}, "output_tokens": TOKENS["out"], "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": TOKENS["in"] + TOKENS["out"]}
    ev = [("response.created", {"type": "response.created", "response": {"id": rid, "status": "in_progress"}})]
    if d[0] == "text":
        item = {"type": "message", "role": "assistant", "id": "msg_" + uuid.uuid4().hex[:12], "content": [{"type": "output_text", "text": d[1]}]}
        ev += [("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": {**item, "content": []}}),
               ("response.output_text.delta", {"type": "response.output_text.delta", "output_index": 0, "content_index": 0, "delta": d[1]}),
               ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item})]
        text = d[1]
    else:
        kind, arg = d[1], d[2]
        cmd = arg if kind == "run" else "printf 'written by the stub\\n' > " + json.dumps(arg)
        tools = {t.get("name") for t in body.get("tools", []) if isinstance(t, dict)}
        name = "shell" if "shell" in tools or "exec_command" not in tools else "exec_command"
        args = {"command": ["bash", "-lc", cmd], "timeout_ms": 10000} if name == "shell" else {"cmd": cmd}
        item = {"type": "function_call", "id": "fc_" + uuid.uuid4().hex[:12], "call_id": "call_" + uuid.uuid4().hex[:12], "name": name, "arguments": json.dumps(args)}
        ev += [("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": item}),
               ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item})]
        text = None
    ev.append(("response.completed", {"type": "response.completed", "response": {"id": rid, "status": "completed", "usage": usage, "output": []}}))
    return ev, text


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def _send_json(self, code, obj):
        data = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _sse(self, events):
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.send_header("connection", "close")
        self.end_headers()
        for name, data in events:
            self.wfile.write(f"event: {name}\ndata: {json.dumps(data)}\n\n".encode())
            self.wfile.flush()
        self.close_connection = True

    def do_GET(self):
        log(self.path, self.headers, None)
        if self.path.startswith("/healthz"):
            return self._send_json(200, {"ok": True})
        if self.path.split("?")[0].endswith("/models"):
            return self._send_json(200, {"data": [], "models": [], "object": "list"})
        self._send_json(404, {"error": {"message": "stub: no such path"}})

    def do_POST(self):
        n = int(self.headers.get("content-length") or 0)
        raw = self.rfile.read(n) if n else b"{}"
        try:
            body = json.loads(raw or b"{}")
        except Exception:
            body = {}
        log(self.path, self.headers, body)
        p = self.path.split("?")[0]
        if p.endswith("/v1/messages"):
            events, text = claude_events(body)
            if body.get("stream"):
                return self._sse(events)
            msg = events[0][1]["message"]
            msg["content"] = [{"type": "text", "text": text or "ok"}]
            msg["stop_reason"] = "end_turn"
            msg["usage"] = {"input_tokens": TOKENS["in"], "output_tokens": TOKENS["out"]}
            return self._send_json(200, msg)
        if p.endswith("/count_tokens"):
            return self._send_json(200, {"input_tokens": 10})
        if p.endswith("/responses"):
            events, _ = codex_events(body)
            return self._sse(events)
        if p.startswith("/api/event_logging") or "telemetry" in p or "statsig" in p:
            return self._send_json(200, {})
        self._send_json(200, {})


if __name__ == "__main__":
    port = 8080
    if "--port" in sys.argv:
        port = int(sys.argv[sys.argv.index("--port") + 1])
    ThreadingHTTPServer(("0.0.0.0", port), H).serve_forever()
