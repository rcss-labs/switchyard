"""Drives a running Core through an update and reports what happened (see test-update.sh).

Usage: test-update.py SOCKET TMUX TMUX_SOCKET OLD NEW [HELPER_COMMAND...]

Without HELPER_COMMAND the update is started with updates.install, as "Update now" does. With it
(macOS, where nobody can answer the password dialog) that command is run instead.
"""

import json
import os
import socket
import subprocess
import sys
import time


def connect(path, seconds=90):
    end = time.time() + seconds
    while time.time() < end:
        try:
            s = socket.socket(socket.AF_UNIX)
            s.settimeout(300)
            s.connect(path)
            return s, s.makefile()
        except OSError:
            time.sleep(0.5)
    sys.exit("Core did not answer")


def show(line):
    params = line.get("params", {})
    if params.get("type") == "update_changed":
        data = params["data"]
        print("  status:", data["phase"], data["progress"], data["error"])
        if data["phase"] == "idle" and data["error"]:
            sys.exit("the update failed: " + data["error"])


def call(conn, method, params=None):
    s, f = conn
    request = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}
    s.sendall((json.dumps(request) + "\n").encode())
    while True:
        text = f.readline()
        if not text:
            raise ConnectionError("closed during " + method)
        line = json.loads(text)
        if line.get("id") == 1:
            if "error" in line:
                sys.exit(f"{method}: {line['error']}")
            return line["result"]
        show(line)


def main():
    path, tmux, tmux_socket, old, new = sys.argv[1:6]
    helper = sys.argv[6:]
    conn = connect(path)
    version = call(conn, "system.ping")["version"]
    assert version == old, f"Core is {version}, expected {old}"

    # A terminal in Core's own tmux server, as an agent has. It must outlive the update.
    os.makedirs(os.path.dirname(tmux_socket), mode=0o700, exist_ok=True)
    tmux = [tmux, "-S", tmux_socket]
    subprocess.run(tmux + ["new-session", "-d", "-s", "update-test", "sleep 9999"], check=True)
    pane = tmux + ["list-panes", "-t", "update-test", "-F", "#{pane_pid}"]
    before = subprocess.check_output(pane, text=True)

    status = call(conn, "updates.check")
    assert status["blocker"] is None, status["blocker"]
    assert status["available"] and status["available"]["version"] == new, status
    print("offered:", status["available"]["version"])
    call(conn, "events.subscribe")
    if helper:
        subprocess.run(helper, check=True)
    else:
        call(conn, "updates.install", {"version": new})
        try:
            while line := conn[1].readline():
                show(json.loads(line))
        except OSError as e:
            print("connection ended:", e)

    end = time.time() + 120
    while True:
        try:
            conn = connect(path)
            version = call(conn, "system.ping")["version"]
        except OSError as e:  # the old Core is just stopping
            version = str(e)
        if version == new:
            break
        assert time.time() < end, f"Core did not become {new}: {version}"
        time.sleep(1)
    print("Core is now", version)
    status = call(conn, "updates.check")
    assert status["available"] is None and status["error"] is None, status
    after = subprocess.check_output(pane, text=True)
    assert before == after, "the terminal session did not survive"
    os.kill(int(after), 0)
    print("the terminal session survived; nothing more is offered")


main()
