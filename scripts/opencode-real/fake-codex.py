#!/usr/bin/env python3
"""A stand-in for `codex` in the trial container, for the switch scenario of session.py.

It answers `--version` and `login status` as Codex does. A start is recorded in
~/fake-codex/starts.jsonl with its arguments. It writes its conversation as a rollout file in
CODEX_HOME, sends the hooks that Switchyard gave it through `yard hook event`, with what Codex
sends on stdin, answers the prompt with a fixed text, and waits until it is stopped.
Python standard library only.
"""
import json
import os
import signal
import subprocess
import sys
import time
import uuid
from datetime import datetime, timezone

ANSWER = "Codex stand-in answer."
HOME = os.environ.get("HOME", "/home/tester")
RECORD = os.path.join(HOME, "fake-codex", "starts.jsonl")
YARD = os.path.join(HOME, "switchyard", "yard")


def stamp():
    return datetime.now(timezone.utc).isoformat()


def append(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a") as out:
        out.write(json.dumps(value) + "\n")


def prompt_of(args):
    """Codex gets the prompt after `--`, as Switchyard's launch puts it."""
    if "--" in args and args.index("--") + 1 < len(args):
        return args[args.index("--") + 1]
    return ""


def hook(event, payload, session):
    body = dict(payload, hook_event_name=event)
    subprocess.run([YARD, "hook", "event", "--agent", "codex", "--session", session],
                   input=json.dumps(body).encode(), check=False)


def stop(signum, frame):
    sys.exit(0)


def main():
    args = sys.argv[1:]
    if args[:1] == ["--version"]:
        print("codex-cli 0.163.0")
        return 0
    if args[:1] == ["login"]:
        print("Logged in using ChatGPT")
        return 0

    prompt = prompt_of(args)
    append(RECORD, {"at": stamp(), "argv": args, "prompt": prompt})
    session = os.environ["SWITCHYARD_SESSION_ID"]
    conversation = str(uuid.uuid4())
    codex_home = os.environ.get("CODEX_HOME") or os.path.join(HOME, ".codex")
    rollout = os.path.join(codex_home, "sessions", "2026", "12", "29",
                           f"rollout-2026-12-29T10-00-00-{conversation}.jsonl")
    cwd = os.getcwd()
    append(rollout, {"timestamp": stamp(), "type": "session_meta",
                     "payload": {"id": conversation, "cwd": cwd}})
    hook("SessionStart", {"session_id": conversation, "source": "startup", "cwd": cwd,
                          "transcript_path": rollout}, session)
    if prompt:
        hook("UserPromptSubmit", {"session_id": conversation, "prompt": prompt}, session)
        append(rollout, {"timestamp": stamp(), "type": "event_msg",
                         "payload": {"type": "user_message", "message": prompt}})
    append(rollout, {"timestamp": stamp(), "type": "event_msg",
                     "payload": {"type": "agent_message", "message": ANSWER}})
    hook("Stop", {"session_id": conversation, "last_assistant_message": ANSWER}, session)

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    while True:
        time.sleep(0.2)


if __name__ == "__main__":
    sys.exit(main())
