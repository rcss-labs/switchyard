#!/usr/bin/env python3
"""compare.py WHAT FILES...: small checks on the snapshots of snap.sh; exit 0 when they hold, else prints why.
  settings BEFORE AFTER   every setting of BEFORE has the same value in AFTER (but those that went with their feature)
  usage BEFORE AFTER      the same usage records (session, model, tokens), at least two
  remote-control-on FILE  the setting remote_control is true
  docker FILE             machine.status has a docker state
  keys FILE               prints the sorted keys of a settings file"""
import json, os, sys
def load(p): return json.load(open(os.path.expanduser(p)))
GONE = {"default_policy", "plan_first_sourced", "plan_first_blank", "sandbox_agents"}
what = sys.argv[1]
if what == "settings":
    b, a = load(sys.argv[2]), load(sys.argv[3])
    miss = {k: (v, a.get(k)) for k, v in b.items() if k not in GONE and a.get(k) != v}
    if miss: print(miss); sys.exit(1)
elif what == "usage":
    f = lambda p: sorted((e["session_id"], e["model"], e["usage"]["input_tokens"], e["usage"]["output_tokens"]) for e in load(p)["entries"])
    b, a = f(sys.argv[2]), f(sys.argv[3])
    if b != a or len(a) < 2: print(b, a); sys.exit(1)
elif what == "remote-control-on":
    if load(sys.argv[2]).get("remote_control") is not True: print(load(sys.argv[2]).get("remote_control")); sys.exit(1)
elif what == "docker":
    d = load(sys.argv[2]).get("docker")
    print(json.dumps(d)[:200])
    if not d or not d.get("state"): sys.exit(1)
elif what == "keys":
    print("\n".join(sorted(load(sys.argv[2]))))
