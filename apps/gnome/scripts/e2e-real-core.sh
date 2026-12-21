#!/usr/bin/env bash
# Runs the GNOME app against the real switchyard-core (not the fake) inside the build image, with a
# temporary HOME, data dir, socket and tmux server, and scripts/fake-agent.sh as the agent.
# Scenario: scratch agent -> gated command -> approve -> diff -> quit -> reopen on the same agent.
# Needs tmux, git, python3, xdotool, Xvfb and the app built. Run from the repo root inside the image:
#   apps/gnome/scripts/dev-run.sh bash /src/apps/gnome/scripts/e2e-real-core.sh OUTDIR
set -euo pipefail

usage() { echo "usage: $0 OUTDIR   (inside the build image with tmux, git, python3, xdotool)"; }
case "${1:-}" in -h | --help | "") usage; exit 2 ;; esac
out="$(realpath -m "$1")"
mkdir -p "$out"

repo=/src
gnome_bin="${CARGO_TARGET_DIR:-/cache/target}/debug/switchyard"
core_target=/cache/target-core
(cd "$repo" && CARGO_TARGET_DIR=$core_target cargo build -q -p switchyard-core -p yard)
core_bin="$core_target/debug/switchyard-core"
yard_bin="$core_target/debug/yard"

work="$(mktemp -d /tmp/sy-gn.XXXXXX)"
chmod 700 "$work"
tmux_server="sy-gn-$$"
mkdir -p "$work/home" "$work/run" "$work/data" "$work/share/icons/hicolor/scalable/apps"
chmod 700 "$work/run"
cp "$repo/branding/switchyard-icon.svg" "$work/share/icons/hicolor/scalable/apps/com.rcsslabs.switchyard.svg"

export HOME="$work/home"
export XDG_RUNTIME_DIR="$work/run"
export XDG_DATA_DIRS="$work/share:/usr/share"
export SWITCHYARD_SECRET_STORE=none
export SWITCHYARD_SOCKET="$work/run/core.sock"
export SWITCHYARD_DATA_DIR="$work/data"
export SWITCHYARD_TMUX_SERVER="$tmux_server"
export SWITCHYARD_CLAUDE="$repo/scripts/fake-agent.sh"
export GIT_CONFIG_GLOBAL="$work/gitconfig"
export GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
git config --global user.email e2e@example.com
git config --global user.name e2e
git config --global init.defaultBranch main

pids=()
cleanup() {
  local status=$?
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
  tmux -S "$SWITCHYARD_DATA_DIR/tmux/server.sock" kill-server 2>/dev/null || true
  for p in "${pids[@]}"; do wait "$p" 2>/dev/null || true; done
  rm -rf "$work"
  if [[ $status -ne 0 ]]; then echo "e2e-real-core FAILED (exit $status)" >&2; fi
  exit $status
}
trap cleanup EXIT INT TERM
fail() { echo "FAIL: $*" >&2; exit 1; }
step() { echo "== $*"; }

"$core_bin" >"$work/core.log" 2>&1 &
pids+=($!)
for _ in $(seq 1 100); do [[ -S $SWITCHYARD_SOCKET ]] && break; sleep 0.1; done
[[ -S $SWITCHYARD_SOCKET ]] || { cat "$work/core.log" >&2; fail "core did not start"; }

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
pane() { tmux -S "$SWITCHYARD_DATA_DIR/tmux/server.sock" capture-pane -p -t "=$1:"; }
wait_pane() {
  for _ in $(seq 1 100); do pane "$1" | grep -qF -- "$2" && return 0; sleep 0.1; done
  pane "$1" >&2 || true; fail "pane $1 never showed: $2"
}
type_line() { tmux -S "$SWITCHYARD_DATA_DIR/tmux/server.sock" send-keys -t "=$1:" -l -- "$2"; tmux -S "$SWITCHYARD_DATA_DIR/tmux/server.sock" send-keys -t "=$1:" Enter; }

step "scratch agent"
sid="$("$yard_bin" new --json --scratch --name gnome-e2e --no-plan-first | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
for _ in $(seq 1 150); do
  [[ "$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["state"]')" == running ]] && break; sleep 0.1
done
tgt="$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["tmux_target"]')"
wait_pane "$tgt" "fake agent ready"
spath="$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["path"]')"
echo "hello from the agent" >"$spath/notes.txt"

step "a gated command waits for approval"
type_line "$tgt" "run curl https://e2e.example/x"
wait_pane "$tgt" "Do you want to proceed?"
for _ in $(seq 1 100); do
  pending="$(rpc approvals.list "{\"session_id\":\"$sid\",\"pending_only\":true}")"
  [[ "$(field "$pending" 'len(x)')" -ge 1 ]] && break; sleep 0.1
done
[[ "$(field "$pending" 'len(x)')" -ge 1 ]] || fail "no approval was raised"
aid="$(field "$pending" 'x[0]["id"]')"

Xvfb :78 -screen 0 1440x900x24 -nolisten tcp >/dev/null 2>&1 &
pids+=($!)
export DISPLAY=:78
sleep 1

app() { # app <screen args...>; leaves the app running in the background, pid in $app_pid
  dbus-run-session -- "$gnome_bin" "$@" >"$work/app.log" 2>&1 &
  app_pid=$!
  pids+=("$app_pid")
}

step "the app shows the approval banner for the agent"
app --screen "agent:$sid:terminal"
sleep 6
import -window root "$out/real-approval-banner.png"
view="$HOME/.local/state/switchyard/gnome-view.json"
grep -q "$sid" "$view" || fail "the selected agent was not remembered"

step "approve, then open the diff"
"$yard_bin" approve "$aid" >/dev/null
wait_pane "$tgt" "fake agent ready (resumed"
# Approving a network call restarts the agent; the terminal view must follow by itself.
for n in 2 5 9 14; do sleep 3; import -window root "$out/real-after-approve-$n.png"; done
cp "$out/real-after-approve-14.png" "$out/real-after-approve.png"
cp "$work/app.log" "$out/app-after-approve.log"
grep -v "accessibility bus" "$work/app.log" | grep -qi "critical\|warning\|panick" && { cat "$work/app.log" >&2; fail "the app logged a problem while following the restarted agent"; } || true
xdotool key ctrl+shift+q || true
sleep 2
kill "$app_pid" 2>/dev/null || true
wait "$app_pid" 2>/dev/null || true
app --screen "agent:$sid:diff"
sleep 6
import -window root "$out/real-diff.png"
xdotool key ctrl+shift+q || true
sleep 2
kill "$app_pid" 2>/dev/null || true
wait "$app_pid" 2>/dev/null || true

step "quit, reopen: back on the same agent and tab"
grep -q "\"$sid\"" "$view" || fail "view state lost the agent"
app
sleep 7
import -window root "$out/real-reopened.png"
grep -v "accessibility bus" "$work/app.log" | grep -qi "critical\|panick" && { cat "$work/app.log" >&2; fail "the app logged a critical error"; } || true
[[ "$(field "$(rpc sessions.get "{\"id\":\"$sid\"}")" 'x["state"]')" != "" ]] || fail "agent gone"
echo "e2e-real-core: ok (screenshots in $out)"
