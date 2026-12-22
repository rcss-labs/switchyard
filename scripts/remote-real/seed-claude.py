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

# The launch gives the CLI exactly its own environment, so the stand-in is named in the user
# settings of this made-up home, as an owner would name a proxy.
base = os.environ.get("RR_API", "http://sy-rr-api:8080")
os.makedirs(os.path.expanduser("~/.claude"), exist_ok=True)
with open(os.path.expanduser("~/.claude/settings.json"), "w") as f:
    json.dump({"env": {"ANTHROPIC_BASE_URL": base, "ANTHROPIC_API_KEY": key,
                       "DISABLE_AUTOUPDATER": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"}}, f)
