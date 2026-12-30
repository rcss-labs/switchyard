# A stand-in for the app, for the routine of scripts/servers-real.sh and databases-real.sh: it
# says that it can host terminals, and opens one for each agent that Core asks one for. Nobody
# types anything. Runs in Core's container only.
import json
import socket
import subprocess

core = socket.socket(socket.AF_UNIX)
core.connect("/run/sy/core.sock")


def send(number, method, params):
    call = {"jsonrpc": "2.0", "id": number, "method": method, "params": params}
    core.sendall((json.dumps(call) + "\n").encode())


send(1, "events.subscribe", {})
send(2, "terminals.register", {"client_id": "sy-app"})
terminals = []
for line in core.makefile("rb"):
    event = json.loads(line).get("params") or {}
    if event.get("type") == "terminal_wanted":
        session = event["data"]["session_id"]
        command = "sleep infinity | script -qfc '/opt/sy/yard run --client-id sy-app %s' /dev/null" % session
        terminals.append(subprocess.Popen(["sh", "-c", command], stdout=subprocess.DEVNULL))
