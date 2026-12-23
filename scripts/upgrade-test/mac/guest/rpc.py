#!/usr/bin/env python3
"""rpc.py [--admin] METHOD [JSON]: one JSON-RPC call to Core's socket; prints the result (or the error, exit 1).
--admin is for versions before 0.1.6, whose Core asks for a token before it changes anything."""
import json, os, socket, sys

def default_socket():
    return os.environ.get("SWITCHYARD_SOCKET") or os.path.expanduser("~/Library/Application Support/Switchyard/core.sock")

def call(method, params=None, admin=False, sock=None):
    path = sock or default_socket()
    def one(m, p):
        s = socket.socket(socket.AF_UNIX); s.settimeout(120); s.connect(path)
        s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": m, "params": p}) + "\n").encode())
        buf = b""
        while not buf.endswith(b"\n"):
            c = s.recv(1 << 20)
            if not c: raise SystemExit("connection closed during " + m)
            buf += c
        return json.loads(buf)
    if admin:
        unlocked = one("admin.unlock", None)
        if "result" in unlocked:  # versions from 0.1.6 have no such call and ask for no token
            params = dict(params or {}); params["admin_token"] = unlocked["result"]["admin_token"]
    return one(method, params if params is not None else None)

if __name__ == "__main__":
    a = sys.argv[1:]
    admin = False
    if a and a[0] == "--admin": admin, a = True, a[1:]
    r = call(a[0], json.loads(a[1]) if len(a) > 1 else None, admin)
    if "error" in r:
        print(json.dumps(r["error"])); sys.exit(1)
    print(json.dumps(r["result"], indent=1))
