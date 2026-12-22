#!/usr/bin/env python3
"""A first-run state for Claude Code with the made-up key: onboarding done, the key accepted.
The folder-trust dialog is left alone on purpose; the owner answers it in the terminal."""
import json, os, sys
key = os.environ.get("ANTHROPIC_API_KEY", "sk-ant-api03-made-up-for-the-test-0000000000000000")
path = os.path.expanduser("~/.claude.json")
state = {"hasCompletedOnboarding": True, "theme": "dark", "numStartups": 5,
         "customApiKeyResponses": {"approved": [key[-20:]], "rejected": []}}
with open(path, "w") as f:
    json.dump(state, f)
os.chmod(path, 0o600)
