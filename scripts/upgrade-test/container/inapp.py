#!/usr/bin/env python3
"""inapp.py [stop_agents]: the app's own update: check, install, print every event with its time; then reconnect to the new Core."""
import json, os, socket, sys, time
sys.path.insert(0, "/opt/up")
path = os.path.join(os.environ["XDG_RUNTIME_DIR"], "switchyard.sock")
def conn():
    s = socket.socket(socket.AF_UNIX); s.settimeout(300); s.connect(path); return s, s.makefile()
def call(c, i, m, p=None):
    c[0].sendall((json.dumps({"jsonrpc":"2.0","id":i,"method":m,"params":p or {}})+"\n").encode())
    while True:
        l = c[1].readline()
        if not l: raise SystemExit("closed during "+m)
        j = json.loads(l)
        if j.get("id") == i: return j
t0 = time.time()
c = conn(); print("core:", call(c, 1, "system.ping")["result"]["version"])
st = call(c, 2, "updates.check")["result"]; print("offered:", (st["available"] or {}).get("version"), "blocker:", st["blocker"])
call(c, 3, "events.subscribe")
p = {"version": "0.1.2"}
r = call(c, 4, "updates.install", p); print("install ->", json.dumps(r)[:300])
if "error" in r and len(sys.argv) > 1:
    p["stop_agents"] = True; r = call(c, 5, "updates.install", p); print("install(stop_agents) ->", json.dumps(r)[:300])
try:
    for l in c[1]:
        j = json.loads(l); d = (j.get("params") or {}).get("data") or {}
        if (j.get("params") or {}).get("type") == "update_changed":
            print("%5.1fs update_changed phase=%s progress=%s error=%r" % (time.time()-t0, d.get("phase"), d.get("progress"), d.get("error")))
except OSError as e: print("connection ended:", e)
print("connection closed after %.1fs" % (time.time()-t0))
for _ in range(60):
    try:
        c = conn(); v = call(c, 1, "system.ping")["result"]["version"]
        if v == "0.1.2": break
    except OSError: pass
    time.sleep(1)
print("core now", v); print(json.dumps(call(c, 2, "updates.check")["result"]))
