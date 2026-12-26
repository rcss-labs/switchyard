#!/usr/bin/env python3
"""A stand-in for a model provider: OpenAI's chat completions on loopback, answers from a script.

The script is chosen by the word `CASE:name` in the last user message. No model is asked and no
account exists. Every request is appended to --log, so that what OpenCode sends can be read.
"""
import argparse
import json
import re
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = "sk-invented-for-the-trial"
# Each request counts differently, so that totals and growth can be told apart.
USAGE = {"prompt_tokens": 1000, "completion_tokens": 100, "total_tokens": 1100,
         "prompt_tokens_details": {"cached_tokens": 400},
         "completion_tokens_details": {"reasoning_tokens": 30}}


def text_of(message):
    content = message.get("content")
    if isinstance(content, list):
        return " ".join(part.get("text", "") for part in content if isinstance(part, dict))
    return content or ""


def script(body):
    """Returns ("text", words), ("tool", name, arguments), ("slow",) or ("error",)."""
    messages = body.get("messages", [])
    tools = [t["function"]["name"] for t in body.get("tools") or []]
    case, after = "plain", 0
    for message in messages:
        found = re.findall(r"CASE:(\w+)", text_of(message)) if message.get("role") == "user" else []
        if found:
            case, after = found[-1], 0
        elif message.get("role") == "tool":
            after += 1
    if not tools:
        return ("text", "A trial title")
    if case == "error":
        return ("error",)
    if case == "slow":
        return ("slow",)
    if after:
        return ("text", f"Finished the case {case}.")

    def call(names, arguments):
        for name in names:
            if name in tools:
                return ("tool", name, arguments)
        return ("text", f"No tool of {names} among {tools}.")

    if case in ("shell", "childshell"):
        return call(["shell", "bash"], {"command": "echo trial-shell-ran", "description": "say a word"})
    if case == "longshell":
        return call(["shell", "bash"], {"command": "sleep 300", "description": "a long command"})
    if case == "env":
        return call(["shell", "bash"], {"command": "env | cut -d= -f1 | sort | tr '\\n' ' '; "
                                        "echo; test -n \"$OPENCODE_PASSWORD\" && echo PASSWORD-SEEN || echo PASSWORD-NOT-SEEN",
                                        "description": "list variable names"})
    # Outside the project is the folder beside it.
    if case == "outread":
        return call(["read"], {"path": "/home/tester/outside/there.txt"})
    if case == "outwrite":
        return call(["write"], {"path": "/home/tester/outside/new.txt", "content": "a note outside"})
    if case == "outshell":
        return call(["shell", "bash"], {"command": "echo trial-outside-ran", "workdir": "/home/tester/outside",
                                        "description": "say a word elsewhere"})
    if case == "inedit":
        return call(["edit"], {"path": "inside.txt", "oldString": "old", "newString": "new"})
    if case == "write":
        return call(["write"], {"path": "note.txt", "content": "a note"})
    if case == "failtool":
        return call(["read"], {"path": "/nowhere/at/all"})
    if case == "question":
        return call(["question"], {"questions": [{"question": "Which colour?", "header": "Colour",
                                                  "options": [{"label": "Red", "description": "warm"},
                                                              {"label": "Blue", "description": "cool"}]}]})
    if case == "child":
        return call(["subagent", "task"], {"agent": "general", "subagent_type": "general",
                                           "description": "a child", "prompt": "CASE:childshell"})
    return ("text", "Hello from the stand-in provider.")


class Handler(BaseHTTPRequestHandler):
    log_file = None

    def log_message(self, *_):
        pass

    def reply(self, status, value):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.reply(200, {"object": "list", "data": [{"id": "scripted", "object": "model"}]})

    def chunk(self, delta, finish=None, usage=None):
        value = {"id": "chatcmpl-trial", "object": "chat.completion.chunk", "created": 0,
                 "model": "scripted",
                 "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
        if usage:
            value["usage"] = usage
        self.wfile.write(f"data: {json.dumps(value)}\n\n".encode())
        self.wfile.flush()

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
        step = script(body)
        if self.log_file:
            with open(self.log_file, "a") as log:
                log.write(json.dumps({"path": self.path, "step": step, "body": body}) + "\n")
        if self.headers.get("Authorization") != f"Bearer {KEY}":
            return self.reply(401, {"error": {"message": "wrong key"}})
        if step[0] == "error":
            return self.reply(400, {"error": {"message": "the stand-in refuses this one",
                                              "type": "invalid_request_error"}})
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        try:
            self.chunk({"role": "assistant"})
            if step[0] == "slow":
                for _ in range(60):
                    self.chunk({"content": "still going "})
                    time.sleep(1)
                self.chunk({}, "stop", USAGE)
            elif step[0] == "text":
                self.chunk({"content": step[1]})
                self.chunk({}, "stop", USAGE)
            else:
                self.chunk({"tool_calls": [{"index": 0, "id": f"call_{time.time_ns()}",
                                            "type": "function",
                                            "function": {"name": step[1],
                                                         "arguments": json.dumps(step[2])}}]})
                self.chunk({}, "tool_calls", USAGE)
            self.wfile.write(b"data: [DONE]\n\n")
        except (BrokenPipeError, ConnectionResetError):
            pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=4200)
    parser.add_argument("--log")
    args = parser.parse_args()
    Handler.log_file = args.log
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
