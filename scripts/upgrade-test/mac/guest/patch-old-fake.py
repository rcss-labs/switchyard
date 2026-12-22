#!/usr/bin/env python3
"""Reads the stand-in of 0.1.1 (scripts/fake-agent.sh at v0.1.1) on stdin, writes it with the "work"
line that came later (a turn that has started), so that one agent can be working before the update."""
import sys

text = sys.stdin.read()
marker = "    exit) exit 0 ;;"
work = (
    "    work) printf '{\"hook_event_name\":\"UserPromptSubmit\",\"session_id\":\"agent-own-id\"}'"
    ' | bash -c "$event_command" || true; echo working ;;\n'
)
if marker not in text:
    sys.exit("the stand-in has no exit line to put the work line before")
sys.stdout.write(text.replace(marker, work + marker))
