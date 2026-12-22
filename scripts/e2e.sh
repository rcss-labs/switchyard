#!/usr/bin/env bash
# End-to-end check with the real binaries and real git, and a fake agent in real terminals.
#
# Scenario (docs/plan.md, acceptance item 2):
#   scratch session -> gated call -> approve -> finish -> discard
#   plan-first session -> plan captured -> approve the plan
#   worktree session -> diff -> finish
#   restart Core under a live session; kill both and bring every agent back
#
# Everything lives under a temporary HOME; nothing touches your real
# app support directory, keychain, accounts or agents. Leaves no processes behind.
set -euo pipefail

usage() {
  echo "usage: scripts/e2e.sh [--no-build]"
  echo "Runs the end-to-end scenario against target/debug/{switchyard-core,yard}."
}
build=1
case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  --no-build) build=0 ;;
  "") ;;
  *) usage >&2; exit 64 ;;
esac

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
if [[ $build -eq 1 ]]; then
  (cd "$repo_root" && cargo build -q -p switchyard-core -p yard)
fi
core_bin="$repo_root/target/debug/switchyard-core"
yard_bin="$repo_root/target/debug/yard"
[[ -x "$core_bin" && -x "$yard_bin" ]] || { echo "build switchyard-core and yard first" >&2; exit 1; }
command -v python3 >/dev/null || { echo "python3 is required" >&2; exit 1; }

# Short path: unix socket paths are limited to about 104 bytes on macOS.
work="$(mktemp -d /tmp/sy-e2e.XXXXXX)"
chmod 700 "$work"
mkdir -p "$work/term" "$work/home" "$work/run" "$work/data"
chmod 700 "$work/run"

# A clean environment: no AWS keys or tokens can leak in, and nothing points at real data.
for var in $(env | sed -n 's/^\(AWS_[A-Za-z_]*\)=.*/\1/p'); do unset "$var"; done
unset GITHUB_TOKEN GH_TOKEN JIRA_API_TOKEN SLACK_TOKEN
export HOME="$work/home"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SWITCHYARD_CLAUDE="$repo_root/scripts/fake-agent.sh"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
git config --global user.email e2e@example.com
git config --global user.name e2e
git config --global init.defaultBranch main

core_pid=""
cleanup() {
  local status=$?
  close_terminals
  [[ -n "$core_pid" ]] && kill "$core_pid" 2>/dev/null || true
  [[ -n "$core_pid" ]] && wait "$core_pid" 2>/dev/null || true
  rm -rf "$work"
  if [[ $status -ne 0 ]]; then echo "e2e FAILED (exit $status)" >&2; fi
  exit $status
}
trap cleanup EXIT INT TERM

fail() { echo "FAIL: $*" >&2; exit 1; }
step() { echo "== $*"; }

start_core() {
  rm -f "$SWITCHYARD_SOCKET"
  "$core_bin" >"$work/core.log" 2>&1 &
  core_pid=$!
  for _ in $(seq 1 100); do
    [[ -S "$SWITCHYARD_SOCKET" ]] && return 0
    kill -0 "$core_pid" 2>/dev/null || { cat "$work/core.log" >&2; fail "core exited"; }
    sleep 0.1
  done
  fail "core did not start"
}

# rpc <method> [json params]: prints the JSON result, fails on an error response.
rpc() {
  python3 - "$SWITCHYARD_SOCKET" "$1" "${2:-null}" <<'PY'
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(30); s.connect(sys.argv[1])
s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[2], "params": json.loads(sys.argv[3])}) + "\n").encode())
buf = b""
while not buf.endswith(b"\n"):
    chunk = s.recv(65536)
    if not chunk: sys.exit("connection closed")
    buf += chunk
r = json.loads(buf)
if "error" in r: sys.exit("rpc error: " + json.dumps(r["error"]))
print(json.dumps(r["result"]))
PY
}

# field <json> <python expression over x>
field() { python3 -c 'import json,sys; x=json.loads(sys.argv[1]); print(eval(sys.argv[2]))' "$1" "$2"; }

wait_state() {  # wait_state <session id> <state>
  for _ in $(seq 1 150); do
    s="$(rpc sessions.get "{\"id\":\"$1\"}")"
    [[ "$(field "$s" 'x["state"]')" == "$2" ]] && return 0
    sleep 0.1
  done
  fail "session $1 never reached $2 (now: $(field "$s" 'x["state"]'))"
}

# A terminal for the agent of a session, as an app opens one: `yard run` on a pty.
# Its screen is $work/term/<id>.out; what is written to <id>.in is typed.
open_terminal() {  # open_terminal <session id>
  local t="$work/term/$1"
  rm -f "$t.in"; mkfifo "$t.in"
  python3 - "$yard_bin" "$1" "$t" 2>"$t.err" <<'PY' &
import fcntl, os, pty, select, struct, sys, termios
yard, session, t = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.execv(yard, [yard, "run", session])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 160, 0, 0))
keys = os.open(t + ".in", os.O_RDWR)
with open(t + ".out", "ab", buffering=0) as screen:
    while True:
        for ready in select.select([fd, keys], [], [])[0]:
            try:
                data = os.read(ready, 65536)
            except OSError:
                data = b""
            if ready == keys:
                os.write(fd, data)
            elif data:
                screen.write(data)
            else:
                sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) & 255)
PY
  echo $! >"$t.pid"
}
close_terminal() {  # close_terminal <session id>
  local pid
  pid="$(cat "$work/term/$1.pid" 2>/dev/null)" || return 0
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  rm -f "$work/term/$1.pid"
}
close_terminals() {
  local t
  for t in "$work"/term/*.pid; do
    if [[ -e "$t" ]]; then t="${t##*/}"; close_terminal "${t%.pid}"; fi
  done
}
wait_screen() {  # wait_screen <session id> <text>
  for _ in $(seq 1 150); do
    grep -qF -- "$2" "$work/term/$1.out" 2>/dev/null && return 0
    sleep 0.1
  done
  tail -n 40 "$work/term/$1.out" "$work/term/$1.err" "$work/core.log" >&2 || true
  fail "the terminal of $1 never showed: $2"
}
type_line() { printf '%s\r' "$2" >"$work/term/$1.in"; }
new_session() {  # prints the id once the agent is prepared
  local id
  id="$("$yard_bin" new --json "$@" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
  for _ in $(seq 1 150); do
    [[ "$(field "$(rpc sessions.get "{\"id\":\"$id\"}")" 'x["state"]')" != preparing ]] && { echo "$id"; return 0; }
    sleep 0.1
  done
  fail "session $id is still being prepared"
}

step "start core"
start_core

step "scratch: create"
sid="$(new_session --scratch --name e2e-scratch --no-plan-first)"
open_terminal "$sid"
wait_screen "$sid" "fake agent ready"
scratch_path="$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["path"]')"
[[ -d "$scratch_path/.git" ]] || fail "scratch is not a git repository"

step "scratch: an allowed call runs without asking"
type_line "$sid" "run ls"
wait_screen "$sid" "ran: ls"

step "scratch: the agent's own socket refuses everything but its own hooks"
type_line "$sid" "probe"
wait_screen "$sid" "probe: all refused own hook: allow"

step "scratch: a gated call asks, is approved from yard, and runs"
type_line "$sid" "run curl https://e2e.example/x"
approval=""
for _ in $(seq 1 50); do
  pending="$(rpc approvals.list "{\"session_id\":\"$sid\",\"pending_only\":true}")"
  approval="$(field "$pending" 'x[0]["id"] if x else ""')"
  [[ -n "$approval" ]] && break
  sleep 0.1
done
[[ -n "$approval" ]] || fail "no pending approval was recorded"
"$yard_bin" approve "$approval" >/dev/null
# Approving a network host opens it through a restart in the same terminal, with the conversation
# and the message to retry the call.
wait_screen "$sid" "(resumed $sid)"
wait_screen "$sid" "Retry the same call"
type_line "$sid" "run curl https://e2e.example/x"
wait_screen "$sid" "ran: curl https://e2e.example/x"
all="$(rpc approvals.list "{\"session_id\":\"$sid\"}")"
[[ "$(field "$all" 'x[0]["decision"]')" == "once" ]] || fail "approval was not recorded as once"

step "scratch: finish and discard"
rpc sessions.finish "{\"id\":\"$sid\",\"steps\":{\"open_draft_pr\":false,\"comment_back\":false,\"export_to_obsidian\":false,\"remove_worktree\":false}}" >/dev/null
[[ "$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["state"]')" == "done" ]] || fail "finish did not end the session"
rpc sessions.discard "{\"id\":\"$sid\"}" >/dev/null
[[ ! -e "$scratch_path" ]] || fail "discard left the scratch folder"

step "plan first: plan is captured and approved"
pid="$(new_session --scratch --name e2e-plan --plan-first --prompt "add a feature")"
open_terminal "$pid"
wait_state "$pid" waiting_on_me
wait_screen "$pid" "plan sent"
plan="$(rpc sessions.plan "{\"id\":\"$pid\"}")"
[[ "$(field "$plan" '"do the thing" in (x["markdown"] or "")')" == "True" ]] || fail "plan was not captured: $plan"
rpc sessions.approve_plan "{\"id\":\"$pid\"}" >/dev/null
wait_state "$pid" running
wait_screen "$pid" "plan is approved"
rpc sessions.discard "{\"id\":\"$pid\"}" >/dev/null

step "worktree: create, diff, finish"
repo="$work/repo"
mkdir "$repo"
git -C "$repo" init -q
echo base >"$repo/a.txt"
git -C "$repo" add .
git -C "$repo" commit -q -m init
wid="$(new_session --repo "$repo" --branch e2e/feature --name e2e-worktree --no-plan-first)"
open_terminal "$wid"
wait_screen "$wid" "fake agent ready"
wt_path="$(field "$(rpc sessions.get "{\"id\":\"$wid\"}")" 'x["path"]')"
echo changed >"$wt_path/b.txt"
diff="$(rpc sessions.diff "{\"id\":\"$wid\"}")"
[[ "$(field "$diff" '"b.txt" in x["patch"]')" == "True" ]] || fail "diff does not show the change"
rpc sessions.finish "{\"id\":\"$wid\",\"steps\":{\"open_draft_pr\":false,\"comment_back\":false,\"export_to_obsidian\":false,\"remove_worktree\":false}}" >/dev/null
[[ "$(field "$(rpc sessions.get "{\"id\":\"$wid\"}")" 'x["state"]')" == "done" ]] || fail "worktree finish did not end the session"

step "restart: a live agent goes on without Core and is adopted"
rid="$(new_session --scratch --name e2e-restart --no-plan-first)"
open_terminal "$rid"
wait_screen "$rid" "fake agent ready"
kill "$core_pid"; wait "$core_pid" 2>/dev/null || true
start_core
type_line "$rid" "run ls"
wait_screen "$rid" "ran: ls"
if grep -qF "(resumed" "$work/term/$rid.out"; then fail "the agent was started again"; fi
sleep 6 # longer than Core waits for an agent to be adopted
[[ "$(field "$(rpc sessions.get "{\"id\":\"$rid\"}")" 'x.get("terminal")')" == "elsewhere" ]] || fail "the live agent was not adopted"
argv="$(rpc sessions.attach_command "{\"id\":\"$rid\"}")"
[[ "$(field "$argv" 'x["argv"][0].startswith("/")')" == "True" ]] || fail "attach command does not use an absolute path"

step "reboot: Core and every terminal die, every agent comes back with its conversation"
pid="$(new_session --scratch --name e2e-reboot-plan --prompt "do it" --plan-first)"
open_terminal "$pid"
wait_state "$pid" waiting_on_me
wait_screen "$pid" "plan sent"
kill -9 "$core_pid"; wait "$core_pid" 2>/dev/null || true
close_terminals
rm -f "$work/term/$rid.out" "$work/term/$pid.out"
start_core
for id in "$rid" "$pid"; do
  # An app is asked for a terminal once Core knows that the old run is over.
  for _ in $(seq 1 150); do
    [[ "$(field "$(rpc sessions.get "{\"id\":\"$id\"}")" 'x.get("terminal")')" == None ]] && break
    sleep 0.1
  done
  open_terminal "$id"
done
wait_screen "$rid" "(resumed $rid)"
wait_screen "$pid" "(resumed $pid)"
plan_session="$(rpc sessions.get "{\"id\":\"$pid\"}")"
[[ "$(field "$plan_session" 'x["waiting_reason"]')" == "plan_ready" ]] || fail "the plan is no longer waiting after a reboot"
if grep -qF "plan sent" "$work/term/$pid.out"; then fail "a resumed agent repeated its first prompt"; fi
[[ "$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["state"]')" == "done" ]] || fail "a finished agent came back"
type_line "$rid" "run ls"
wait_screen "$rid" "ran: ls"

echo "e2e passed"
