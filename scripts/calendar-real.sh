#!/usr/bin/env bash
# One run of a real Core from the sign-in to the summary, against a stand-in of Google
# (scripts/calendar-real/google.py). No Google account is used and no request leaves this
# computer for Google.
#
# Switchyard is a Core of this tree with a home, data folder, socket and secret store of its own,
# all in a temporary folder. Nothing of a Switchyard that is running here is read or changed.
# Every `scenario_*` function prints PASS or FAIL lines.
set -euo pipefail
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404)); then
  echo "calendar-real: bash 4.4 or newer is needed (macOS ships 3.2: brew install bash)" >&2
  exit 3
fi
# A failed request inside $(...) stops the script too.
shopt -s inherit_errexit

usage() {
  cat <<U
usage: scripts/calendar-real.sh [-h|--help]

Starts a stand-in of Google's sign-in and Calendar API on a free loopback port, builds
Switchyard's Core and starts it with a temporary home and SWITCHYARD_GOOGLE_URL set to the
stand-in. It plays the apps and the browser and checks:
  - "no" at Google, and one permission only, save nothing
  - a sign-in ends with the account and its calendars, only its own one on
  - the row says how long the owner is free before the next meeting
  - in a meeting a notice does not arrive; "Show them now" sends one summary, and the same
    meeting does not hold again
  - a restart of Core in a meeting loses no held notice, and the summary comes once
  - the same with a hold by hand and no meeting
  - before a meeting one notice names the agent that waits (scripts/fake-agent.sh stands in for
    Claude)
  - a login that ended is told by a notice and in the row, and its meetings hold nothing
  - no token, code, client secret or meeting title is in a file or log line of Core

The notice that is held is a real one: the stand-in also answers as a Yumdrake that refuses the
token. The temporary folder is removed at the end, also after a failure or Ctrl-C. A run takes a
few minutes, as Core looks at its clock every 30 seconds, and longer when Core is built.

Needs Linux (elsewhere Core would use the owner's key store), curl, jq, python3 and cargo.

Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here, 130 interrupted.
U
}

case "${1:-}" in
  '') ;;
  -h|--help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }

client_id=123456789012-standin.apps.googleusercontent.com
work=""
core_pid=""
core_socket=""
google_pid=""
listener_pid=""
signin_pid=""
terminal_pid=""
contained=()
listeners=0
flip=true
page=""
failures=0
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# A reader that went away (`| tee` and Ctrl-C) must not stop the cleanup at its first line.
say() { echo "calendar-real: $1" || true; }
pass() { say "PASS: $1"; }
fail() { say "FAIL: $1" >&2; failures=$((failures + 1)); }
die() { say "$1" >&2; exit "${2:-1}"; }
# A check that nothing later can do without.
abort() {
  fail "$1"
  if [[ -s $work/core.log ]]; then
    say "the end of Core's log:" >&2
    tail -n 20 "$work/core.log" >&2 || true
  elif [[ -e $work/core.log ]]; then
    say "Core's log is empty" >&2
  fi
  if [[ -s $work/google.log ]]; then
    say "the last requests the stand-in got:" >&2
    tail -n 10 "$work/google.log" >&2 || true
  fi
  exit 1
}

stop() { # pid
  local _
  [[ -n $1 ]] || return 0
  if kill "$1" 2>/dev/null; then
    for _ in $(seq 1 50); do
      kill -0 "$1" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL "$1" 2>/dev/null || true
  fi
  wait "$1" 2>/dev/null || true
}

# A command that Core had running outlives it, and would write into $work after it is removed.
# All that this run started, and only that, has its home under $work.
stop_stragglers() {
  local signal pids _
  [[ -n $work ]] || return 0
  for signal in TERM KILL; do
    for _ in $(seq 1 20); do
      pids="$(grep -lsaF "HOME=$work/" /proc/[0-9]*/environ | cut -d/ -f3 || true)"
      [[ -n $pids ]] || return 0
      # shellcheck disable=SC2086 # one argument for each number.
      kill -s "$signal" $pids 2>/dev/null || true
      sleep 0.1
    done
  done
  fail "processes of this run are left: $pids"
}

cleanup() {
  local status=$?
  trap - EXIT
  # A second Ctrl-C, or a reader that is gone, must not leave half of it behind.
  trap '' INT TERM HUP PIPE
  stop "$signin_pid"
  stop "$terminal_pid"
  stop "$listener_pid"
  stop "$core_pid"
  stop "$google_pid"
  stop_stragglers
  if [[ -n $work ]] && ! rm -rf "$work"; then
    fail "$work could not be removed"
  fi
  [[ $status -ne 0 && $status -ne 3 && $status -ne 130 ]] && status=1
  [[ $failures -gt 0 && $status -eq 0 ]] && status=1
  if [[ $status -eq 0 ]]; then say "all checks passed"; else say "failed (exit $status)" >&2; fi
  exit "$status"
}

require_tools() {
  local tool
  [[ "$(uname -s)" == Linux ]] || die "needs Linux: elsewhere Core would use the owner's key store" 3
  for tool in curl jq python3 cargo; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
}

# Built with nothing of the caller's environment but what cargo needs.
build_core() {
  say "building Switchyard's Core and yard"
  local keep=(HOME="$HOME" PATH="$PATH" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}") name
  for name in CARGO_HOME RUSTUP_HOME CARGO_TARGET_DIR; do
    [[ -z ${!name:-} ]] || keep+=("$name=${!name}")
  done
  (cd "$root" && env -i "${keep[@]}" cargo build -q -p switchyard-core -p yard) || abort "Core did not build"
  core_bin="${CARGO_TARGET_DIR:-$root/target}/debug/switchyard-core"
  yard_bin="${CARGO_TARGET_DIR:-$root/target}/debug/yard"
}

# ---- the stand-in ----------------------------------------------------------------

start_google() {
  : >"$work/google.log"
  # An access token of 30 seconds is near its end at once, so that Core renews it at each round
  # and finds out about an ended login without a restart.
  env -i PATH=/usr/bin:/bin HOME="$work/home" STANDIN_CLIENT_SECRET="$client_secret" \
    "$(command -v python3)" -I "$root/scripts/calendar-real/google.py" --port-file "$work/google.port" \
    --log "$work/google.log" --client-id "$client_id" --access-seconds 30 \
    >"$work/google.err" 2>&1 </dev/null &
  google_pid=$!
  local _
  for _ in $(seq 1 100); do
    [[ -s $work/google.port ]] && break
    kill -0 "$google_pid" 2>/dev/null || break
    sleep 0.1
  done
  [[ -s $work/google.port ]] || { cat "$work/google.err" >&2; abort "the stand-in of Google did not start"; }
  google="http://127.0.0.1:$(cat "$work/google.port")"
  say "the stand-in of Google answers on $google"
}

# jq reads ~/.jq, so it gets the home of this run.
jq() { env HOME="$work/home" jq "$@"; }

# Nothing of the caller's curl settings or proxy.
web() { curl -q --noproxy '*' -sS --max-time 20 "$@"; }

control() { # name, body
  web -f -o /dev/null --data-binary "$2" "$google/control/$1" || abort "the stand-in did not take $1 $2"
}

# The meeting "Sprint review" begins this many seconds from now.
move_meeting() { control meeting "{\"in_seconds\": $1, \"minutes\": 30}"; }

# ---- Switchyard ------------------------------------------------------------------

# A key store, and the programs Core asks about it, that keep everything in $work.
write_secret_store() {
  mkdir -p "$work/secrets"
  cat >"$work/bin/secret-tool" <<E
#!/usr/bin/env bash
entry="$work/secrets/\${*: -3:1}.\${*: -1}"
case "\$1" in
  store) cat >"\$entry" ;;
  lookup) [[ -f \$entry ]] && cat "\$entry" ;;
  clear) rm -f "\$entry" ;;
  *) exit 2 ;;
esac
E
  printf '#!/bin/sh\necho "b false"\n' >"$work/bin/busctl"
  printf '#!/bin/sh\nexit 1\n' >"$work/bin/kwallet-query"
  # Claude for the one agent of the run: it says its version to Core and else is fake-agent.sh.
  cat >"$work/bin/fake-agent" <<E
#!/bin/sh
[ "\$1" != --version ] || { echo "2.1.300 (Claude Code)"; exit 0; }
exec "$root/scripts/fake-agent.sh" "\$@"
E
  printf '[user]\n\tname = e2e\n\temail = e2e@example.invalid\n[init]\n\tdefaultBranch = main\n' >"$work/home/.gitconfig"
  chmod 700 "$work/bin/"*
}

# What runs a program of this run with nothing of the caller's environment: no token, no session
# bus and a home of its own. An array, not a function, so that `&` gives the program's own pid.
set_contained() {
  contained=(env -i HOME="$work/home" USER=e2e SHELL=/bin/sh PATH="$work/bin:/usr/bin:/bin" TERM=xterm-256color
    XDG_RUNTIME_DIR="$work/run" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent DOCKER_HOST=unix:///nonexistent
    SWITCHYARD_SOCKET="$work/run/core.sock" SWITCHYARD_DATA_DIR="$work/data" SWITCHYARD_AGENT_SOCKET_DIR="$work/agents"
    SWITCHYARD_SECRET_STORE=secret-service SWITCHYARD_CLAUDE="$work/bin/fake-agent" SWITCHYARD_CODEX=/bin/false
    SWITCHYARD_GOOGLE_URL="$google")
}

start_core() {
  core_socket="$work/run/core.sock"
  "${contained[@]}" "$core_bin" >>"$work/core.log" 2>&1 </dev/null &
  core_pid=$!
  local _
  for _ in $(seq 1 100); do
    [[ -S $core_socket ]] && break
    kill -0 "$core_pid" 2>/dev/null || break
    sleep 0.1
  done
  [[ -S $core_socket ]] || abort "Core did not start"
}

# rpc METHOD, parameters on stdin (none: </dev/null): prints the result. A request that fails ends
# the run here, with a FAIL line and the end of Core's log, wherever it was made.
rpc() {
  python3 -I -c '
import json, socket, sys
try:
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(60)
    s.connect(sys.argv[1])
    params = json.loads(sys.stdin.read().strip() or "null")
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[2], "params": params}) + "\n").encode())
    answer = json.loads(s.makefile("rb").readline())
except (OSError, ValueError) as error:
    sys.exit("rpc " + sys.argv[2] + ": " + str(error))
if "error" in answer:
    sys.exit("rpc " + sys.argv[2] + ": " + answer["error"].get("message", ""))
print(json.dumps(answer["result"]))
' "$core_socket" "$1" || abort "the request $1 to Core failed"
}

# One request on a connection that stays open until the process is stopped; every line Core sends
# is written to the file. `calendar.sign_in` is cancelled when its connection closes, and events
# come only on a connection that subscribed.
hold_open() { # method, file: sets held_pid
  : >"$2"
  env -i PATH=/usr/bin:/bin HOME="$work/home" "$(command -v python3)" -I -c '
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[2]}) + "\n").encode())
with open(sys.argv[3], "ab", buffering=0) as out:
    for line in s.makefile("rb"):
        out.write(line)
' "$core_socket" "$1" "$2" </dev/null >/dev/null &
  held_pid=$!
  local _
  for _ in $(seq 1 100); do
    [[ $(wc -l <"$2") -gt 0 ]] && return 0
    sleep 0.1
  done
  abort "Core did not answer $1"
}

# The events, on a connection of its own for each Core.
listen() {
  stop "$listener_pid"
  listeners=$((listeners + 1))
  hold_open events.subscribe "$work/events.$listeners.jsonl"
  listener_pid=$held_pid
}

# wait_for SECONDS "what is waited for" COMMAND...
wait_for() {
  local deadline=$((SECONDS + $1)) what="$2"
  shift 2
  until "$@"; do
    ((SECONDS < deadline)) || abort "waited in vain: $what"
    sleep 1
  done
}

# Whether the answer of METHOD satisfies the jq filter.
core_says() { # method, filter
  local answer
  answer="$(rpc "$1" </dev/null)"
  jq -e "$2" <<<"$answer" >/dev/null
}

# The notices that arrived, one JSON object a line.
notices() {
  cat "$work"/events.*.jsonl | jq -c 'select(.method == "event") | .params | select(.type == "notice") | .data'
}
count_notices() { notices | jq -s "[.[] | select($1)] | length"; }
has_notices() { (($(count_notices "$1") >= $2)); }

# Core asks Google at once when a calendar setting is saved with another value. The one flipped
# here changes nothing of these events, which all have guests. The card (calendar.accounts) asks
# too, but only once a minute.
ask_now() {
  local calendar
  calendar="$(rpc settings.get </dev/null | jq -c --argjson on "$flip" '.calendar | .without_guests = $on')"
  rpc settings.save >/dev/null <<<"{\"settings\":{\"calendar\":$calendar}}"
  if [[ $flip == true ]]; then flip=false; else flip=true; fi
}

# A Yumdrake token that the stand-in refuses makes Core send one "is not connected any more".
make_notice() {
  rpc connectors.connect >/dev/null <<<"{\"name\":\"yumdrake\",\"site\":\"$google\",\"token\":\"invented-token\",\"unchecked\":true}"
  rpc inbox.refresh </dev/null >/dev/null
  wait_for 30 "Yumdrake's refusal" core_says connectors.list 'any(.[]; .name == "yumdrake" and .state == "refused")'
}
refused_yumdrake='.connector == "yumdrake"'

# ---- the sign-in -----------------------------------------------------------------

# Asks for the address and plays the browser: to the stand-in, and on to Core's own port.
sign_in() { # sets page, what Core showed the browser
  local url
  stop "$signin_pid"
  hold_open calendar.sign_in "$work/signin.json"
  signin_pid=$held_pid
  url="$(jq -re '.result.url' <"$work/signin.json")" || abort "calendar.sign_in: $(cat "$work/signin.json")"
  [[ $url == "$google/o/oauth2/v2/auth?"* ]] || abort "the sign-in address is not the stand-in's"
  page="$(web -f -L --max-redirs 1 "$url")" || abort "the browser did not get through the sign-in"
}

no_token_saved() {
  local left
  left="$(find "$work/secrets" -name '*.calendar.*' ! -name '*.calendar.client' | wc -l)"
  ((left == 0))
}

refused_sign_in() { # how the stand-in answers, the sentence
  control sign-in "{\"mode\": \"$1\"}"
  sign_in
  wait_for 30 "the sign-in to fail" core_says calendar.accounts '.sign_in.state == "failed"'
  core_says calendar.accounts ".sign_in.problem | contains(\"$2\")" ||
    abort "with $1 the sign-in says $(rpc calendar.accounts </dev/null | jq -c .sign_in)"
  core_says calendar.accounts '.accounts == []' || abort "with $1 an account was saved"
  no_token_saved || abort "with $1 a token is in the key store"
}

scenario_client() {
  core_says system.ping '.capabilities | contains(["calendar", "hold"])' ||
    abort "this Core has no capability calendar and hold"
  CLIENT_ID="$client_id" SECRET="$client_secret" jq -n '{client_id: $ENV.CLIENT_ID, secret: $ENV.SECRET}' |
    rpc calendar.set_client >/dev/null
  core_says calendar.accounts ".client_id == \"$client_id\"" || abort "the client was not saved"
  pass "the client is set"
}

scenario_refused_sign_ins() {
  refused_sign_in denied "Sign-in was cancelled."
  pass "no at Google saves nothing"
  refused_sign_in one-scope "needs both permissions"
  pass "one permission only saves nothing"
}

scenario_sign_in() {
  control sign-in '{"mode": "ok"}'
  sign_in
  [[ $page == *"Switchyard is connected"* ]] || abort "the browser was shown: $page"
  wait_for 30 "the account" core_says calendar.accounts '.accounts | length == 1'
  core_says calendar.accounts '.sign_in == null and (.accounts[0] | .account == "dana@example.com" and
      .state == "connected" and ([.calendars[] | [.name, .on]] | sort) == [["Dana", true], ["Holidays", false], ["Team", false]])' ||
    abort "the accounts are $(rpc calendar.accounts </dev/null | jq -c .accounts)"
  grep -rqF STANDIN-RT- "$work/secrets" || abort "no refresh token is in the key store"
  pass "the sign-in ends with the account, its three calendars and only its own one on"
}

# ---- the meeting and the hold ----------------------------------------------------

scenario_free() {
  ask_now
  wait_for 90 "the next meeting" core_says calendar.now '.next.title == "Sprint review"'
  core_says calendar.now '.meeting == null and .problem == null and (.free_minutes | . >= 40 and . <= 48) and
      (.next.join_url | startswith("https://"))' ||
    abort "calendar.now is $(rpc calendar.now </dev/null)"
  core_says hold.get '.on == false' || abort "something holds before the meeting: $(rpc hold.get </dev/null)"
  grep -q '"pageToken"' "$work/google.log" || abort "Core did not ask for a second page"
  if grep -qE 'calendars/(team|holidays)' "$work/google.log"; then
    fail "a calendar that is off was asked for its events"
  fi
  pass "the row says how long the owner is free before Sprint review"
}

# So that "no notice arrived" later says something.
scenario_notice_arrives() {
  make_notice
  wait_for 10 "the notice without a hold" has_notices "$refused_yumdrake" 1
  pass "without a hold the notice arrives"
}

scenario_meeting() {
  local before
  move_meeting -60
  ask_now
  wait_for 90 "the hold of the meeting" core_says hold.get '.on and .reason == "meeting"'
  core_says calendar.now '.meeting.title == "Sprint review"' || abort "the row is $(rpc calendar.now </dev/null)"
  before="$(count_notices "$refused_yumdrake")"
  make_notice
  wait_for 10 "the notice to be kept" core_says hold.get '.held >= 1'
  sleep 2
  (($(count_notices "$refused_yumdrake") == before)) || abort "a notice arrived during the meeting"
  (($(count_notices '.kind == "hold_summary"') == 0)) || abort "a summary came before the end of the hold"
  pass "in the meeting the notice is held"

  rpc hold.release </dev/null >/dev/null
  wait_for 10 "the summary" has_notices '.kind == "hold_summary"' 1
  has_notices '.kind == "hold_summary" and .title == "While you were in Sprint review" and
      (.body | contains("Yumdrake") and contains("is not connected any more"))' 1 ||
    abort "the summary is $(notices | grep hold_summary)"
  # Longer than a tick of the calendar, which finds the same meeting again.
  ask_now
  sleep 35
  core_says hold.get '.on == false' || abort "the meeting holds again after \"Show them now\""
  (($(count_notices '.kind == "hold_summary"') == 1)) || abort "there is more than one summary"
  pass "\"Show them now\" sends one summary and the same meeting does not hold again"
}

scenario_restart() {
  local before held
  # "Show them now" holds again only for a meeting that starts after it: this one begins now.
  move_meeting -5
  ask_now
  wait_for 90 "the hold of the next meeting" core_says hold.get '.on and .reason == "meeting"'
  before="$(count_notices "$refused_yumdrake")"
  make_notice
  wait_for 10 "the notice to be kept" core_says hold.get '.held >= 1'
  held="$(rpc hold.get </dev/null | jq .held)"
  [[ -s $work/data/held_notices.json ]] || abort "there is no file of held notices"
  stop "$core_pid"
  core_pid=""
  rm -f "$core_socket" # so that the new Core is waited for, not the old one's socket
  start_core
  listen
  # Core waits for the calendar before it decides; the meeting still runs, so the hold goes on.
  wait_for 90 "the meeting after the restart" core_says calendar.now '.meeting.title == "Sprint review"'
  sleep 35
  core_says hold.get ".on and .reason == \"meeting\" and .held >= $held" ||
    abort "after the restart hold.get is $(rpc hold.get </dev/null), $held were held"
  (($(count_notices '.kind == "hold_summary"') == 1)) || abort "a summary came at the restart"
  (($(count_notices "$refused_yumdrake") == before)) || abort "a held notice arrived at the restart"
  rpc hold.release </dev/null >/dev/null
  wait_for 10 "the summary after the restart" has_notices '.kind == "hold_summary"' 2
  sleep 20
  (($(count_notices '.kind == "hold_summary"') == 2)) || abort "the summary of the restart came more than once"
  (($(count_notices '.kind == "hold_summary" and .title == "While you were in Sprint review" and
      (.body | contains("Yumdrake") and contains("is not connected any more"))') == 2)) ||
    abort "the summary is $(notices | grep hold_summary | tail -n 1)"
  pass "a restart in a meeting keeps the held notice, and the summary comes once"
}

# One agent, run by `yard run` on a pty as an app runs it, with a question in its terminal.
start_waiting_agent() {
  local session
  session="$("${contained[@]}" "$yard_bin" new --json --scratch --name e2e-waits 2>>"$work/yard.err" | jq -re .id)" ||
    abort "no agent was made: $(cat "$work/yard.err")"
  wait_for 60 "the agent's folder" core_says_of "$session" '.state != "preparing"'
  mkfifo "$work/keys"
  "${contained[@]}" "$(command -v python3)" -I -c '
import os, pty, select, sys
yard, session, keys_path, screen_path = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.execv(yard, [yard, "run", session])
keys = os.open(keys_path, os.O_RDWR)
with open(screen_path, "ab", buffering=0) as screen:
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
                sys.exit(0)
' "$yard_bin" "$session" "$work/keys" "$work/screen" </dev/null >/dev/null 2>"$work/terminal.err" &
  terminal_pid=$!
  wait_for 30 "the agent in its terminal" grep -qsF "fake agent ready" "$work/screen"
  printf 'ask May I run make?\r' >"$work/keys"
  wait_for 30 "the agent to wait for the owner" core_says_of "$session" '.state == "waiting_on_me"'
}

core_says_of() { # session, filter
  local answer
  answer="$(rpc sessions.get <<<"{\"id\":\"$1\"}")"
  jq -e "$2" <<<"$answer" >/dev/null
}

# Nothing holds here: the last meeting was released and none runs.
scenario_word_before() {
  local until
  move_meeting 10800
  ask_now
  wait_for 90 "the meeting to be gone" core_says calendar.now '.meeting == null and .next == null'
  start_waiting_agent
  (($(count_notices '.kind == "meeting_soon"') == 0)) || abort "a word before came with no meeting near"
  move_meeting 300
  ask_now
  wait_for 90 "the word before the meeting" has_notices '.kind == "meeting_soon"' 1
  # It lasts 30 minutes.
  until="$(rpc calendar.now </dev/null | jq -re .next.end)"
  until="$(date -d "$until" +%H:%M)"
  has_notices ".kind == \"meeting_soon\" and (.title | test(\"^Sprint review in [45] minutes$\")) and
      .body == \"1 agent waits for you: e2e-waits. They wait until $until.\"" 1 ||
    abort "the word before is $(notices | grep meeting_soon)"
  # Longer than a tick.
  sleep 35
  (($(count_notices '.kind == "meeting_soon"') == 1)) || abort "the word before came more than once"
  pass "before the meeting one notice names the agent that waits"
}

scenario_by_hand() {
  local before
  move_meeting 10800
  ask_now
  wait_for 90 "the meeting to be gone" core_says calendar.now '.meeting == null and .next == null'
  rpc hold.start <<<'{"minutes":60}' >/dev/null
  core_says hold.get '.on and .reason == "manual" and .held == 0' || abort "hold.get is $(rpc hold.get </dev/null)"
  before="$(count_notices "$refused_yumdrake")"
  make_notice
  wait_for 10 "the notice to be kept" core_says hold.get '.held >= 1'
  sleep 2
  (($(count_notices "$refused_yumdrake") == before)) || abort "a notice arrived during the hold by hand"
  rpc hold.release </dev/null >/dev/null
  wait_for 10 "the third summary" has_notices '.kind == "hold_summary"' 3
  has_notices '.kind == "hold_summary" and .title == "While notifications were held"' 1 ||
    abort "the summary is $(notices | grep hold_summary | tail -n 1)"
  core_says hold.get '.on == false' || abort "the hold did not end"
  pass "a hold by hand keeps the notice and sends its own summary"
}

scenario_login_ended() {
  control end-logins '{}'
  ask_now
  wait_for 90 "the account to be refused" core_says calendar.accounts '.accounts[0].state == "refused"'
  # The login is a few minutes old, so the notice names a project in "Testing".
  wait_for 10 "the notice of the ended login" has_notices \
    '.kind == "connector_refused" and .connector == "calendar" and (.body | contains("Testing"))' 1
  wait_for 40 "the row to say it" core_says calendar.now \
    '(.problem // "") | contains("dana@example.com") and contains("hold nothing")'
  # One that would hold: it starts after the last click.
  move_meeting -5
  ask_now
  sleep 35
  core_says hold.get '.on == false' || abort "the meeting of an ended login holds"
  (($(count_notices '.connector == "calendar"') == 1)) || abort "the ended login was told more than once"
  pass "a login that ended is told once and in the row, and holds nothing"
}

# Every file and log line Core wrote. The key store, and what the script itself wrote of Core's
# answers, are not among them. The stand-in's tokens and codes all begin with STANDIN-.
scenario_nothing_written() {
  local where=("$work/data" "$work/home" "$work/run" "$work/agents" "$work/core.log") found what
  [[ -s $work/data/calendar.json ]] || abort "there is no calendar.json to read"
  for what in STANDIN- "$client_secret" "Sprint review"; do
    # Sockets are not read.
    found="$(printf '%s\n' "$what" | grep -rlaF --devices=skip -f - "${where[@]}" || true)"
    [[ -z $found ]] || fail "a token, the secret or a meeting title is in: $found"
  done
  if grep -qaF -e STANDIN- -e "$client_secret" "$work/google.log"; then
    fail "the stand-in wrote a token or the secret into its log"
  fi
  ((failures)) || pass "no token, code, secret or meeting title is in a file or log line of Core"
}

main() {
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  trap 'exit 1' PIPE
  umask 077
  # Core's sockets are in it, and their paths must stay short whatever TMPDIR is.
  work="$(mktemp -d /tmp/sy-cal.XXXXXX)"
  local dir
  for dir in bin home data run agents; do mkdir "$work/$dir"; done
  client_secret="invented-secret-$(od -An -N12 -tx1 /dev/urandom | tr -d ' \n')"
  build_core
  write_secret_store
  start_google
  set_contained
  start_core
  listen
  scenario_client
  scenario_refused_sign_ins
  scenario_sign_in
  scenario_free
  scenario_notice_arrives
  scenario_meeting
  scenario_restart
  scenario_by_hand
  scenario_word_before
  scenario_login_ended
  scenario_nothing_written
}

main
