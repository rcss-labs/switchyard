#!/usr/bin/env bash
# The GNOME app against the real Core with the direct terminal (SWITCHYARD_DIRECT_TERMINAL=1), a
# stand-in agent (scripts/fake-agent.sh) and a virtual display. No tmux anywhere.
# Scenario: start with the window on another page (the agent's terminal is never shown), answer and type,
# switch agents, quit with agents working (the question), reopen (they come back), kill the app, kill Core.
# Needs git, python3, xdotool, Xvfb, dbus-launch and the app built. Inside the build image:
#   apps/gnome/scripts/dev-run.sh bash /src/apps/gnome/scripts/e2e-direct.sh OUTDIR
set -euo pipefail

usage() { echo "usage: $0 OUTDIR   (inside the build image with git, python3, xdotool, dbus-x11)"; }
case "${1:-}" in -h | --help | "") usage; exit 2 ;; esac
out="$(realpath -m "$1")"
mkdir -p "$out"

repo=/src
gnome_bin="${CARGO_TARGET_DIR:-/cache/target}/debug/switchyard"
core_target=/cache/target-core
(cd "$repo" && CARGO_TARGET_DIR=$core_target cargo build -q -p switchyard-core -p yard)
core_bin="$core_target/debug/switchyard-core"
yard_bin="$core_target/debug/yard"

work="$(mktemp -d /tmp/sy-dt.XXXXXX)"
chmod 700 "$work"
cd "$work" # not inside a checkout: git and the agent must not see one
mkdir -p "$work/home" "$work/run" "$work/data" "$work/share/icons/hicolor/scalable/apps"
chmod 700 "$work/run"
cp "$repo/branding/switchyard-icon.svg" "$work/share/icons/hicolor/scalable/apps/com.rcsslabs.switchyard.svg"

export HOME="$work/home"
export XDG_RUNTIME_DIR="$work/run"
export XDG_DATA_DIRS="$work/share:/usr/share"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SWITCHYARD_DIRECT_TERMINAL=1
export SWITCHYARD_CLAUDE="$repo/scripts/fake-agent.sh"
export PATH="$core_target/debug:$PATH"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
export FAKE_AGENT_LOG="$work/fake.log"
export LANG=C.UTF-8
export GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1 GTK_A11Y=none
git config --global user.email e2e@example.com
git config --global user.name e2e
git config --global init.defaultBranch main

pids=()
cleanup() {
  local status=$?
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  pkill -f fake-agent.sh 2>/dev/null || true
  for p in "${pids[@]}"; do wait "$p" 2>/dev/null || true; done
  rm -rf "$work"
  if [[ $status -ne 0 ]]; then echo "e2e-direct FAILED (exit $status)" >&2; fi
  exit $status
}
trap cleanup EXIT INT TERM
fail() { echo "FAIL: $*" >&2; shot "failure"; for x in "${a:-}" "${b:-}"; do [[ -n $x ]] && echo "session $x: $(rpc sessions.get "{\"id\":\"$x\"}" 2>&1 | python3 -c "import json,sys; x=json.loads(sys.stdin.read()); print({k:x.get(k) for k in (\"state\",\"terminal\",\"waiting_reason\",\"interruption\",\"failure_reason\")})" 2>&1)" >&2; done; tail -20 "$work/core.log" >&2 || true; echo "--- app.log" >&2; grep -v "accessibility" "$work/app.log" | tail -20 >&2 || true; echo "--- fake agents" >&2; tail -8 "$work/fake.log" >&2 || true; echo "--- processes" >&2; ps -eo pid,args | grep -E "yard|fake-agent|switchyard" | grep -v grep >&2 || true; exit 1; }
step() { echo "== $*"; }
shot() { import -window root "$out/direct-$1.png" 2>/dev/null || true; }

core_pid=""
start_core() {
  "$core_bin" >>"$work/core.log" 2>&1 &
  core_pid=$!
  pids+=("$core_pid")
  for _ in $(seq 1 100); do [[ -S $SWITCHYARD_SOCKET ]] && break; sleep 0.1; done
  [[ -S $SWITCHYARD_SOCKET ]] || fail "core did not start"
}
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
field() { python3 -c 'import json,sys; x=json.loads(sys.argv[1]); print(eval(sys.argv[2]))' "$1" "$2"; }
get() { field "$(rpc sessions.get "{\"id\":\"$1\"}")" "x.get(\"$2\") or ''"; }
wait_for() { # wait_for WHAT SECONDS COMMAND...
  local what=$1 secs=$2; shift 2
  for _ in $(seq 1 $((secs * 5))); do "$@" && return 0; sleep 0.2; done
  fail "timed out waiting for $what"
}
state_is() { [[ "$(get "$1" state)" == "$2" ]]; }
terminal_is() { [[ "$(get "$1" terminal)" == "$2" ]]; }
agents_alive() { pgrep -fc 'fake-agent.sh' || true; }
agents_alive_is() { [[ "$(agents_alive)" -eq "$1" ]]; }

eval "$(dbus-launch --sh-syntax)"
pids+=("$DBUS_SESSION_BUS_PID")
Xvfb :78 -screen 0 1280x800x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=:78
sleep 1

app_pid=""
start_app() { # start_app [--screen X]
  "$gnome_bin" "$@" >>"$work/app.log" 2>&1 &
  app_pid=$!
  pids+=("$app_pid")
}
open_agent() { # open_agent ID: like clicking it in the list
  gdbus call --session --dest com.rcsslabs.switchyard --object-path /com/rcsslabs/switchyard \
    --method org.gtk.Actions.Activate open-agent "[<('$1','terminal')>]" "{}" >/dev/null
}
click_terminal() { xdotool mousemove 700 450 click 1; sleep 0.3; }
press() { xdotool key --delay 150 "$@"; }
say() { xdotool type --delay 40 -- "$1"; xdotool key Return; }

start_core
step "the app starts on another page: no agent terminal is shown"
start_app --screen inbox
sleep 4
rpc sessions.list >/dev/null

step "a new agent: Core wants a terminal, the app makes one although it is not shown"
a="$("$yard_bin" new --json --scratch --name e2e-a --no-plan-first | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
wait_for "agent A to run in this app's terminal" 30 terminal_is "$a" live
wait_for "the CLI of A" 10 agents_alive_is 1
shot a-hidden

step "show it, answer the folder question, type to it"
open_agent "$a"
sleep 2
click_terminal
press Down Return
sleep 2
say "run curl https://e2e.example/x"
for _ in $(seq 1 50); do
  pending="$(rpc approvals.list "{\"session_id\":\"$a\",\"pending_only\":true}")"
  [[ "$(field "$pending" 'len(x)')" -ge 1 ]] && break; sleep 0.2
done
[[ "$(field "$pending" 'len(x)')" -ge 1 ]] || fail "typing into the terminal did not reach the agent (no approval)"
shot a-typed

step "approve a network host from outside the terminal: the agent restarts in the same terminal and works"
aid="$(field "$pending" 'x[0]["id"]')"
"$yard_bin" approve "$aid" >/dev/null
wait_for "the restarted CLI" 20 agents_alive_is 1
sleep 2
click_terminal
say "work"
wait_for "A to be working" 20 state_is "$a" running
shot a-working
pid_a="$(pgrep -f fake-agent.sh | head -1)"

step "a second agent while the first is on screen, then switch between them"
b="$("$yard_bin" new --json --scratch --name e2e-b --no-plan-first | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
wait_for "agent B to run" 30 terminal_is "$b" live
wait_for "both CLIs" 10 agents_alive_is 2
open_agent "$b"; sleep 2; click_terminal; press Down Return; sleep 2
shot b-shown
open_agent "$a"; sleep 2
shot a-again
kill -0 "$pid_a" || fail "switching agents ended the first one"

step "quit with agents working: the question names them; Cancel keeps everything"
echo "states: A=$(get "$a" state)/$(get "$a" waiting_reason) B=$(get "$b" state)/$(get "$b" waiting_reason)"
gdbus call --session --dest com.rcsslabs.switchyard --object-path /com/rcsslabs/switchyard \
  --method org.gtk.Actions.Activate quit "[]" "{}" >/dev/null
sleep 2
shot quit-question
xdotool mousemove 546 490 click 1 # the Cancel button of the dialog
sleep 1
kill -0 "$app_pid" || fail "Cancel quit the app"
agents_alive_is 2 || fail "Cancel stopped an agent"

step "quit for real"
gdbus call --session --dest com.rcsslabs.switchyard --object-path /com/rcsslabs/switchyard \
  --method org.gtk.Actions.Activate quit "[]" "{}" >/dev/null
sleep 2
shot quit-question-2
xdotool mousemove 733 490 click 1
sleep 1
shot quit-clicked
# # the Quit button of the dialog
for _ in $(seq 1 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.2; done
kill -0 "$app_pid" 2>/dev/null && fail "the app did not quit after Quit"
wait_for "agents stopped" 15 agents_alive_is 0
cause="$(field "$(rpc sessions.get "{\"id\":\"$a\"}")" '(x.get("interruption") or {}).get("cause","")')"
echo "interruption of A after Quit: '$cause'"
[[ "$cause" == app_quit ]] || fail "Core did not record app_quit (got '$cause')"

step "reopen: the agents come back"
start_app
wait_for "A back in a terminal" 40 terminal_is "$a" live
wait_for "B back in a terminal" 40 terminal_is "$b" live
wait_for "both CLIs" 20 agents_alive_is 2
open_agent "$a"; sleep 3
shot reopened

step "kill the app: the agents are stopped, not orphaned"
# Killed within seconds of a resume, Core calls the resume failed (reported); give it time to settle.
sleep 20
kill -9 "$app_pid"; wait "$app_pid" 2>/dev/null || true
wait_for "agents stopped after the app was killed" 20 agents_alive_is 0
start_app
sleep 8
# What Core makes of a killed app depends on how the CLI dies when its terminal hangs up (the stand-in
# ends cleanly, so its sessions read "done"); only the app's own part is checked: it starts, shows
# the agent, and leaves nothing running.
echo "after the crash: A=$(get "$a" state) B=$(get "$b" state)"
open_agent "$a"; sleep 3
shot after-crash
kill -0 "$app_pid" || fail "the app did not start after a crash"
# Two fresh agents for the rest.
a="$("$yard_bin" new --json --scratch --name e2e-c --no-plan-first | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
wait_for "a new agent to run after the crash" 30 terminal_is "$a" live
b="$("$yard_bin" new --json --scratch --name e2e-d --no-plan-first | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
wait_for "another" 30 terminal_is "$b" live
wait_for "both CLIs" 20 agents_alive_is 2

step "kill Core: agents keep running; Core comes back and the app reconnects"
kill -9 "$core_pid"; wait "$core_pid" 2>/dev/null || true
sleep 3
agents_alive_is 2 || fail "killing Core stopped an agent"
shot core-down
start_core
wait_for "Core to know A is live again" 40 terminal_is "$a" live
agents_alive_is 2 || fail "an agent was lost across the Core restart"
sleep 3
shot core-back
grep -v "accessibility bus" "$work/app.log" | grep -qi "critical\|panick" && { cat "$work/app.log" >&2; fail "the app logged a problem"; } || true
echo "e2e-direct: ok (screenshots in $out)"
