#!/usr/bin/env bash
# Runs inside the container of scripts/opencode-real.sh, never on a computer of the owner: it
# removes OpenCode's database and kills every opencode it finds. It drives the real OpenCode
# against provider.py, records its events into ./out, and prints what the design rests on.
set -euo pipefail

[[ -f /.dockerenv && ${HOME:-} == /home/tester ]] || { echo "record.sh: only inside the trial's container" >&2; exit 3; }

export OPENCODE_PASSWORD=pw-invented
port=4100
B=http://127.0.0.1:$port
out=$HOME/out
work=$HOME/work
mkdir -p "$out" "$work"
cd "$work"
failures=0
stream_pid=""
file=""

say() { echo "record: $*"; }
pass() { say "PASS: $*"; }
fail() { say "FAIL: $*"; failures=$((failures + 1)); }
expect() { local what=$1; shift; if "$@"; then pass "$what"; else fail "$what"; fi; }

api() { curl -sS -u "opencode:$OPENCODE_PASSWORD" -H 'Content-Type: application/json' "$@"; }
json() { python3 -I -c 'import json,sys; v=json.load(sys.stdin); print(eval(sys.argv[1], {"v": v, "json": json}))' "$1"; }
new_id() { echo "ses_$(tr -d - </proc/sys/kernel/random/uuid)"; }
new_session() { api -X POST "$B/api/session" -d "{\"location\":{\"directory\":\"$work\"}}" | json 'v["data"]["id"]'; }
prompt() { api -X POST "$B/api/session/$1/prompt" -d "{\"text\":\"$2\"}" >/dev/null; }
active() { api "$B/api/session/active"; }
info() { api "$B/api/session/$1" | json "$2"; }

server_pids() {
  local p
  for p in $(pgrep -x opencode || true); do
    if tr '\0' ' ' 2>/dev/null </proc/"$p"/cmdline | grep -q ' serve '; then echo "$p"; fi
  done
}
stop_servers() {
  local p
  for p in $(server_pids); do kill "${1:--TERM}" "$p" 2>/dev/null || true; done
  for _ in $(seq 100); do [[ -z $(server_pids) ]] && return 0; sleep 0.05; done
}
serve() {
  TRIAL_SERVER_VAR=yes SWITCHYARD_SESSION_ID=trial-session \
    opencode serve --hostname 127.0.0.1 --port "${1:-$port}" >"/tmp/serve-${1:-$port}.log" 2>&1 &
  for _ in $(seq 200); do
    api -f "http://127.0.0.1:${1:-$port}/api/info" >/dev/null 2>&1 && return 0
    sleep 0.05
  done
  return 1
}

# The events of one case, one JSON object on a line, from a connection of its own.
record() {
  stop_record
  file=$out/$1.jsonl
  : >"$file"
  connect
}
connect() {
  (curl -sSN -u "opencode:$OPENCODE_PASSWORD" "$B/api/event" 2>/dev/null | sed -u -n 's/^data: //p' >>"$file") &
  stream_pid=$!
  seen '"type":"server.connected"' 1
}
stop_record() {
  [[ -n $stream_pid ]] || return 0
  # The braces keep bash's "Terminated" notice out of the output.
  { pkill -f 'curl -sSN' || true; wait "$stream_pid" || true; } 2>/dev/null
  stream_pid=""
}
count() { grep -c -- "$1" "$file" || true; }
# Waits until the recording has $2 lines that match $1.
seen() {
  local _
  for _ in $(seq 300); do
    (($(count "$1") >= $2)) && return 0
    sleep 0.1
  done
  fail "not seen in $(basename "$file"): $1"
}
ended() { seen '"type":"session.execution.\(succeeded\|failed\|interrupted\)"' "${1:-1}"; }
# The types of the recording and what their data says, without the noise.
show() {
  python3 -I - "$file" "${1:-.}" <<'PY'
import json, re, sys
for line in open(sys.argv[1]):
    event = json.loads(line)
    kind = event.get("type", event.get("trial", ""))
    if re.search(sys.argv[2], kind):
        data = event.get("data", event.get("answer", {}))
        print("   ", kind, json.dumps(data)[:330])
PY
}
pending() { api "$B/api/session/$1/permission"; }
request_of() { pending "$1" | json 'v["data"][0]["id"]'; }
form_of() { api "$B/api/session/$1/form" | json 'v["data"][0]["id"]'; }
decide() { api -o /dev/null -w '%{http_code}' -X POST "$B/api/session/$1/permission/$2/reply" -d "$3"; }

screen() { tmux capture-pane -p -t screen | grep -v '^ *$' || true; }
screen_open() {
  tmux kill-session -t screen 2>/dev/null || true
  tmux new-session -d -s screen -x 130 -y 40 "TRIAL_SCREEN_VAR=yes opencode $*; echo EXITED \$?; sleep 600"
}
screen_says() {
  local _
  for _ in $(seq 150); do
    screen | grep -q -- "$1" && return 0
    sleep 0.1
  done
  say "the screen shows instead:" >&2
  screen >&2
  return 1
}
screen_type() { tmux send-keys -t screen -l "$1"; sleep 0.5; tmux send-keys -t screen Enter; }
# Opens the screen and types the first message once the providers have had time to load. Not
# --prompt: see "the first prompt" below.
screen_start() {
  local text=$1
  shift
  screen_open "$@"
  screen_says 'Ask anything' || true
  sleep 3
  screen_type "$text"
}

# The sections below each start and stop their own servers, and can be run alone:
# record.sh real_order first_prompt ...

# As on a computer where OpenCode never ran. The configuration stays.
new_data() { rm -rf ~/.local/share/opencode ~/.local/state/opencode ~/.cache/opencode; }
# provider/model of every assistant message of a session.
models() {
  api "$B/api/session/$1/message?limit=200&order=asc" |
    json '" ".join(m["model"]["providerID"] + "/" + m["model"]["id"] for m in v.get("data", []) if m["type"] == "assistant") or "no assistant message"'
}
# Waits until session $1 has $2 finished assistant messages and nothing runs; 60 s at most.
answered() {
  local _ n
  for _ in $(seq 300); do
    n=$(api "$B/api/session/$1/message?limit=200" | json 'sum(m["type"] == "assistant" and "completed" in m["time"] for m in v.get("data", []))')
    if ((n >= $2)) && [[ $(active) == '{"data":{}}' ]]; then return 0; fi
    sleep 0.2
  done
  return 1
}
users() { api "$B/api/session/$1/message?limit=200" | json 'sum(m["type"] == "user" for m in v.get("data", []))'; }
# Whether session $1 gets its $2nd user message within 5 s.
arrived() {
  local _
  for _ in $(seq 25); do
    (($(users "$1") >= $2)) && return 0
    sleep 0.2
  done
  return 1
}
# The last lines of the screen: the input box and what is in it.
box() { screen | tail -n 7 | tr -s ' ' | grep -v '▀' | tr '\n' '|'; }
# Opens the screen and types $1 the moment the screen shows that it takes input.
type_at_once() {
  local text=$1 _
  shift
  screen_open "$@"
  for _ in $(seq 300); do
    screen | grep -q 'ctrl+p commands' && break
    sleep 0.05
  done
  # The last such line is the input box's: earlier ones belong to messages of the history.
  footer=$(screen | grep -o 'Build · .*' | tail -n 1 | tr -s ' ' || true)
  tmux send-keys -t screen -l "$text"
  sleep 0.2
  tmux send-keys -t screen Enter
}

real_order() {
  say "== 1: the order yard is to use, 20 starts, each on no data"
  local n s child first second third wrong=0 short=0 lost=0
  for n in $(seq 20); do
    stop_servers
    new_data
    serve
    s=$(new_id)
    api -o /dev/null -X POST "$B/api/session" -d "{\"id\":\"$s\",\"location\":{\"directory\":\"$work\"}}"
    record order
    prompt "$s" "CASE:plain first, by API"
    type_at_once "CASE:plain second, typed" --server "$B" --session "$s"
    first=$footer
    answered "$s" 2 || short=$((short + 1))
    second=$(models "$s")
    say "start $n: screen footer when typing [$first] messages: $second"
    stop_record
    tmux kill-session -t screen
    stop_servers
    serve
    type_at_once "CASE:child typed after the resume" --server "$B" --session "$s"
    third=$footer
    if ! arrived "$s" 3; then
      lost=$((lost + 1))
      say "start $n, resumed: the message typed at once was not sent; the screen: $(box)"
      tmux send-keys -t screen Enter
      if arrived "$s" 3; then
        say "start $n, resumed: a second Enter sends it"
      else
        screen_type "CASE:child typed again"
        say "start $n, resumed: typed again, arrived: $(arrived "$s" 3 && echo yes || echo no)"
      fi
    fi
    child=""
    for _ in $(seq 150); do
      child=$(api "$B/api/session?parentID=$s" | json 'v["data"][0]["id"] if v.get("data") else ""')
      [[ -n $child && $(pending "$child") != '{"data":[]}' ]] && break
      sleep 0.2
    done
    if [[ -n $child ]]; then
      decide "$child" "$(request_of "$child")" '{"decision":"once"}' >/dev/null
      answered "$s" 5 || short=$((short + 1))
      say "start $n, resumed: footer [$third] parent: $(models "$s")"
      say "start $n, resumed: child: $(models "$child")"
    else
      short=$((short + 1))
      say "start $n, resumed: footer [$third] no child; parent: $(models "$s")"
      screen
    fi
    if { models "$s"; [[ -z $child ]] || models "$child"; } | tr ' ' '\n' | grep -qvx 'trial/scripted'; then
      wrong=$((wrong + 1))
    fi
    tmux kill-session -t screen
  done
  stop_servers
  rm -f "$out/order.jsonl"
  say "1: starts with a message that did not get trial/scripted: $wrong of 20; with fewer answers than expected: $short"
  say "1: messages typed at once after a resume that were not sent: $lost of 20"
  expect "1: every message of the real order reaches the configured model" test "$wrong" = 0 -a "$short" = 0
}

first_prompt() {
  say "== 1: the screen's --prompt, 20 starts, each on no data"
  local n s got other=0 none=0
  for n in $(seq 20); do
    stop_servers
    new_data
    serve
    s=$(new_id)
    screen_open --server "$B" --session "$s" --prompt "'CASE:plain first'"
    got="no assistant message"
    for _ in $(seq 150); do
      got=$(models "$s" 2>/dev/null || echo "no assistant message")
      [[ $got == "no assistant message" || -z $got ]] || break
      sleep 0.2
    done
    case $got in
      trial/scripted) ;;
      "no assistant message") none=$((none + 1)) ;;
      *) other=$((other + 1)) ;;
    esac
    say "start $n: $got"
    [[ $got == trial/scripted ]] || say "start $n: screen: $(screen | grep -m1 -o 'Build · .*' | tr -s ' ' || true)"
    tmux kill-session -t screen
  done
  stop_servers
  say "1: --prompt, of 20: $other to another model, $none with no assistant message in 30 s"
}

two_on_data() {
  say "== 5: two servers at once on a database that holds data, 10 rounds"
  local round p s up=0 turns=0
  stop_servers
  new_data
  serve
  for _ in 1 2 3; do
    s=$(new_session)
    prompt "$s" "CASE:shell to fill the database"
    for _ in $(seq 100); do [[ $(pending "$s") != '{"data":[]}' ]] && break; sleep 0.1; done
    decide "$s" "$(request_of "$s")" '{"decision":"once"}' >/dev/null
    answered "$s" 2
  done
  stop_servers
  for round in $(seq 10); do
    for p in 4101 4102; do opencode serve --hostname 127.0.0.1 --port "$p" >"/tmp/serve-$p.log" 2>&1 & done
    sleep 3
    for p in 4101 4102; do
      if api -f "http://127.0.0.1:$p/api/info" >/dev/null 2>&1; then
        up=$((up + 1))
        B=http://127.0.0.1:$p
        s=$(new_session)
        prompt "$s" "CASE:plain round $round"
        if answered "$s" 1; then turns=$((turns + 1)); fi
        B=http://127.0.0.1:$port
      else
        say "round $round, port $p did not come up: $(head -c 600 "/tmp/serve-$p.log")"
      fi
    done
    stop_servers
  done
  say "5: on existing data: $up of 20 servers came up, $turns of 20 then ran a turn"
  expect "5: on existing data every server comes up" test "$up" = 20 -a "$turns" = 20

  say "== 5: the server's text when a first start fails on a new database"
  local round_
  for round_ in $(seq 40); do
    new_data
    for p in 4101 4102; do opencode serve --hostname 127.0.0.1 --port "$p" >"/tmp/serve-$p.log" 2>&1 & done
    sleep 3
    for p in 4101 4102; do
      if ! api -f "http://127.0.0.1:$p/api/info" >/dev/null 2>&1; then
        say "round $round_, port $p; still running: $(server_pids | wc -l) of 2; its output:"
        grep -m4 -E 'Error|SQLite|Failed' "/tmp/serve-$p.log" | cut -c1-200
        grep -m1 -oE 'SQLiteError: [^"\\)]*' "/tmp/serve-$p.log" || true
        stop_servers
        return 0
      fi
    done
    stop_servers
  done
  say "5: no first start failed in 40 rounds"
}

totals_after_restart() {
  say "== 7: the totals of a session after a server restart"
  local s
  stop_servers
  new_data
  serve
  s=$(new_session)
  api -o /dev/null -X POST "$B/api/session/$s/model" -d '{"model":{"providerID":"trial","id":"priced"}}'
  prompt "$s" "CASE:plain one"
  answered "$s" 1
  sleep 1
  say "7: before the restart: tokens $(info "$s" 'v["data"]["tokens"]') cost $(info "$s" 'v["data"]["cost"]')"
  stop_servers
  serve
  say "7: after the restart:  tokens $(info "$s" 'v["data"]["tokens"]') cost $(info "$s" 'v["data"]["cost"]')"
  record restart
  prompt "$s" "CASE:plain two"
  answered "$s" 2
  sleep 1
  show 'session\.usage'
  stop_record
  rm "$out/restart.jsonl"
  stop_servers
}

wrong_password() {
  say "== 1: the screen with a wrong password"
  stop_servers
  serve
  local status=0 text
  text=$(OPENCODE_PASSWORD=wrong timeout 30 opencode --server "$B" 2>&1) || status=$?
  say "1: exit $status, first line: $(head -n 1 <<<"$text")"
  expect "1: a wrong password ends the screen" grep -q 'rejected the password' <<<"$text"
  expect "1: with a status that says so" test "$status" != 0 -a "$status" != 124
  stop_servers
}

config_by_environment() {
  say "== a configuration by environment, for the private server alone"
  local name value s before
  before=$(md5sum ~/.config/opencode/opencode.jsonc)
  mkdir -p /tmp/cfgdir
  printf '{"model":"trial/priced"}' >/tmp/cfgdir/opencode.jsonc
  stop_servers
  while IFS='|' read -r name value; do
    new_data
    env "$value" opencode serve --hostname 127.0.0.1 --port "$port" >/tmp/serve-config.log 2>&1 &
    for _ in $(seq 200); do api -f "$B/api/info" >/dev/null 2>&1 && break; sleep 0.05; done
    s=$(new_session)
    prompt "$s" "CASE:shell config"
    sleep 6
    say "$name: model $(models "$s"); asks: $(pending "$s" | grep -o '"action":"[a-z]*"' || echo no)"
    api "$B/api/config" | json '"\n".join("    %s model=%s permissions=%s providers=%s" % (e.get("path"), e["info"].get("model"), [p["effect"] for p in e["info"].get("permissions", [])], list(e["info"].get("providers", {}))) for e in (v["data"] if isinstance(v, dict) else v) if e["type"] == "document")'
    stop_servers
  done <<'CASES'
nothing added|TRIAL_NOTHING=1
CONTENT sets only the model|OPENCODE_CONFIG_CONTENT={"model":"trial/priced"}
CONTENT names a provider of its own|OPENCODE_CONFIG_CONTENT={"model":"second/scripted","providers":{"second":{"package":"@opencode/ai/providers/openai-compatible","settings":{"baseURL":"http://127.0.0.1:4200/v1","apiKey":"sk-invented-for-the-trial"},"models":{"scripted":{}}}}}
CONTENT allows the shell, the file asks|OPENCODE_CONFIG_CONTENT={"permissions":[{"action":"shell","resource":"*","effect":"allow"}]}
OPENCODE_CONFIG_DIR with another model|OPENCODE_CONFIG_DIR=/tmp/cfgdir
CASES
  expect "the owner's file is not changed" test "$(md5sum ~/.config/opencode/opencode.jsonc)" = "$before"
}

# What a request asks for, when the configuration asks for every action; and which fields the tools
# take. Each request is allowed once; one call may ask more than once. A model named gpt-5 is offered
# other tools for files, so one turn goes to the stand-in under that name.
other_permissions() {
  say "== 13: what a permission asks for, when everything asks"
  local s case n=0 id
  stop_servers
  new_data
  mkdir -p "$HOME/outside"
  echo "outside the project" >"$HOME/outside/there.txt"
  echo old >"$work/inside.txt"
  OPENCODE_CONFIG_CONTENT='{"permissions":[{"action":"*","resource":"*","effect":"ask"}],"providers":{"trial":{"models":{"gpt-5":{"capabilities":{"tools":true,"input":["text"],"output":["text"]},"limit":{"context":100000,"output":4000}}}}}}' serve
  record permission_other
  for case in outread outwrite outshell inedit; do
    n=$((n + 1))
    s=$(new_session)
    prompt "$s" "CASE:$case"
    for _ in $(seq 300); do
      for id in $(pending "$s" | json '" ".join(r["id"] for r in v["data"])'); do
        decide "$s" "$id" '{"decision":"once"}' >/dev/null
      done
      (($(count '"type":"session.execution.\(succeeded\|failed\|interrupted\)"') >= n)) && break
      sleep 0.1
    done
    ended "$n"
  done
  stop_record
  show 'permission\.asked|session\.tool\.(called|failed)'
  expect "13: every case asked" test "$(count '"type":"permission.asked"')" -ge 4
  expect "13: every call ran" test "$(count '"type":"session.tool.success"')" = 4
  expect "13: a call outside the project asks for more than its own action" \
    test "$(count '"action":"external_directory"')" -ge 1
  s=$(new_session)
  api -o /dev/null -X POST "$B/api/session/$s/model" -d '{"model":{"providerID":"trial","id":"gpt-5"}}'
  prompt "$s" "CASE:plain other tools"
  answered "$s" 1
  # The last request of each of the two models names its tools.
  python3 -I - /tmp/provider.log >"$out/tool_fields.jsonl" <<'PY'
import json, sys
bodies = [json.loads(line)["body"] for line in open(sys.argv[1])]
last = {b["model"]: b["tools"] for b in bodies if b.get("tools")}
fields = {t["function"]["name"]: list(t["function"]["parameters"].get("properties", {}))
          for model in ("scripted", "gpt-5") for t in last[model]}
for name, names in fields.items():
    print(json.dumps({"tool": name, "fields": names}))
PY
  say "13: the fields of each tool:"
  sed 's/^/    /' "$out/tool_fields.jsonl"
  stop_servers
}

python3 -I "$HOME/provider.py" --log /tmp/provider.log >/tmp/provider.out 2>&1 &
provider=$!
opencode --version
if (($#)); then
  for section in "$@"; do "$section"; done
  say "$failures failed"
  exit $((failures > 0))
fi
serve

say "== 1, 4: the screen joins our server, with an id we made"
record turn
own=$(new_id)
screen_start 'CASE:plain from the screen' --server "$B" --session "$own"
expect "the screen shows the answer" screen_says 'Hello from the stand-in'
ended
expect "1: the screen made and used the session we named" test "$(info "$own" 'v["data"]["id"]')" = "$own"
ours=$(new_id)
body="{\"id\":\"$ours\",\"location\":{\"directory\":\"$work\"}}"
expect "4: POST takes our id" test "$(api -X POST "$B/api/session" -d "$body" | json 'v["data"]["id"]')" = "$ours"
expect "4: POST with it again gives the same session" test "$(api -X POST "$B/api/session" -d "$body" | json 'v["data"]["id"]')" = "$ours"
say "4: an id that does not begin with ses: $(api -X POST "$B/api/session" -d '{"id":"11111111-2222-3333-4444-555555555555"}')"
empty=$(new_id)
screen_open --server "$B" --session "$empty"
screen_says 'Ask anything' || true
sleep 2
say "1: a screen without --prompt, the session before the first message: $(api "$B/api/session/$empty")"
tmux kill-session -t screen
show 'session\.(created|execution|usage)'

say "== 2: the end of a turn"
record turn
s=$(new_session)
prompt "$s" "CASE:plain hello"
ended
expect "2: a turn that worked ends with session.execution.succeeded" test "$(count '"type":"session.execution.succeeded"')" = 1
show 'server|session\.(execution|idle|text\.ended|step|usage)'

record failed_turn
s=$(new_session)
prompt "$s" "CASE:error"
ended
expect "2: a turn that failed ends with session.execution.failed" test "$(count '"type":"session.execution.failed"')" = 1
show 'session\.(execution|step\.failed)'

record interrupted
s=$(new_session)
prompt "$s" "CASE:slow"
seen '"type":"session.step.streamed"\|"type":"session.text.delta"' 1
api -X POST "$B/api/session/$s/interrupt"; echo
ended
expect "2: an interrupted turn ends with session.execution.interrupted" test "$(count '"type":"session.execution.interrupted"')" = 1
show 'session\.(execution|step\.failed)'
expect "2: session.idle is never sent" test "$(cat "$out"/*.jsonl | grep -c '"type":"session.idle"')" = 0

say "== 3, 9: a permission answered by API"
record permission_api
s=$(new_session)
prompt "$s" "CASE:env"
seen '"type":"permission.asked"' 1
say "active: $(active)"
say "open: $(pending "$s")"
r=$(request_of "$s")
say "3: the body {reply}: $(api -X POST "$B/api/session/$s/permission/$r/reply" -d '{"reply":"once"}')"
expect "3: the body {decision} is taken with 204" test "$(decide "$s" "$r" '{"decision":"once"}')" = 204
ended
show 'permission|session\.(execution|tool\.(called|success|failed))'
expect "9: the agent's commands see OPENCODE_PASSWORD" grep -q PASSWORD-SEEN "$file"
expect "9: and the server's variables" grep -q 'SWITCHYARD_SESSION_ID TERM TRIAL_SERVER_VAR' "$file"
prompt "$s" "CASE:shell no"
seen '"type":"permission.asked"' 2
decide "$s" "$(request_of "$s")" '{"decision":"reject"}'; echo
ended 2
prompt "$s" "CASE:shell why"
seen '"type":"permission.asked"' 3
decide "$s" "$(request_of "$s")" '{"decision":"reject","message":"not now"}'; echo
ended 3
show 'permission\.replied|session\.(execution\.[sfi]|tool\.failed)'
prompt "$s" "CASE:shell stop"
seen '"type":"permission.asked"' 4
api -X POST "$B/api/session/$s/interrupt"; echo
ended 4
expect "3: an interrupted request goes without permission.replied" test "$(count '"type":"permission.replied"')" = 3
say "open after the interrupt: $(pending "$s")"

say "== 3: a permission answered on the screen"
record permission_screen
s=$(new_id)
screen_start 'CASE:env on the screen' --server "$B" --session "$s"
expect "3: the screen asks" screen_says 'Permission required'
tmux send-keys -t screen Enter
ended
show 'permission'
expect "the screen's variables do not reach the commands" bash -c "! grep -q TRIAL_SCREEN_VAR '$file'"
say "open: $(pending "$s") active: $(active)"
prompt "$s" "CASE:shell by api"
expect "3: the screen asks again" screen_says 'Permission required'
decide "$s" "$(request_of "$s")" '{"decision":"once"}'; echo
ended 2
sleep 1
expect "3: after a reply by API the screen's dialog is gone" bash -c "! tmux capture-pane -p -t screen | grep -q 'Permission required'"
tmux kill-session -t screen

say "== 8: a form"
record form
s=$(new_session)
prompt "$s" "CASE:question"
seen '"type":"form.created"' 1
say "8: open forms: $(api "$B/api/session/$s/form")"
say "active: $(active)"
expect "8: a reply is taken with 204" test "$(api -o /dev/null -w '%{http_code}' -X POST "$B/api/session/$s/form/$(form_of "$s")/reply" -d '{"answer":{"q0":"Blue"}}')" = 204
ended
prompt "$s" "CASE:question again"
seen '"type":"form.created"' 2
api -o /dev/null -w 'cancel: %{http_code}\n' -X DELETE "$B/api/session/$s/form/$(form_of "$s")"
ended 2
show 'form|session\.(execution\.[sfi]|tool\.(success|failed))'

say "== 6: a child session"
record child
s=$(new_session)
prompt "$s" "CASE:child"
seen '"type":"permission.asked"' 1
seen '"type":"session.execution.succeeded"' 1
child=$(api "$B/api/session?parentID=$s" | json 'v["data"][0]["id"]')
expect "6: the parent's turn has succeeded while its child still asks" grep -q "$child" <<<"$(active)"
say "open under the parent: $(pending "$s")"
say "open under the child: $(pending "$child")"
expect "6: an interrupt of the parent leaves the child running" test "$(api -X POST "$B/api/session/$s/interrupt")" = '{"interrupted":false}'
decide "$child" "$(request_of "$child")" '{"decision":"once"}'; echo
ended 3
show 'session\.(created|execution\.[sfi]|tool\.(called|success|progress))|session\.inbox\.enqueued|permission'
say "6: the parent's own tokens $(info "$s" 'v["data"]["tokens"]'), the child's $(info "$child" 'v["data"]["tokens"]')"

say "== 7: usage"
record usage
s=$(new_session)
api -o /dev/null -X POST "$B/api/session/$s/model" -d '{"model":{"providerID":"trial","id":"priced"}}'
prompt "$s" "CASE:plain priced"
ended
seen '"type":"session.usage.updated"' 2
api -o /dev/null -X POST "$B/api/session/$s/model" -d '{"model":{"providerID":"trial","id":"scripted"}}'
prompt "$s" "CASE:shell unpriced"
seen '"type":"permission.asked"' 1
decide "$s" "$(request_of "$s")" '{"decision":"once"}'; echo
ended 2
show 'session\.(usage|step\.started|step\.ended|model|execution\.[sfi])'
say "7: the session says: tokens $(info "$s" 'v["data"]["tokens"]') cost $(info "$s" 'v["data"]["cost"]')"

say "== cut stream: what is left to ask"
record cut_stream
s=$(new_session)
prompt "$s" "CASE:shell cut"
seen '"type":"permission.asked"' 1
stop_record
ask() { printf '{"trial":"%s","answer":%s}\n' "$1" "$(api "$B$1")" >>"$file"; }
printf '{"trial":"the connection is cut while a permission waits"}\n' >>"$file"
ask /api/session/active
ask "/api/session/$s/permission"
decide "$s" "$(request_of "$s")" '{"decision":"once"}'; echo
for _ in $(seq 100); do [[ $(active) == '{"data":{}}' ]] && break; sleep 0.1; done
printf '{"trial":"the turn has ended; a new connection"}\n' >>"$file"
connect
sleep 1
ask /api/session/active
ask "/api/session/$s/permission"
ask "/api/session/$s"
stop_record
show .
expect "nothing missed is sent again" test "$(count '"type":"session.execution')" = 1
record filtered
(curl -sSN -u "opencode:$OPENCODE_PASSWORD" "$B/api/event?types=session.created&types=session.execution.succeeded" 2>/dev/null >/tmp/filtered) &
sleep 0.5
prompt "$(new_session)" "CASE:plain filtered"
ended
say "types as a repeated parameter: $(grep -o '"type":"[a-z._]*"' /tmp/filtered | tr '\n' ' ')"
stop_record
rm "$out/filtered.jsonl"

say "== 1: the server dies under the screen"
s=$(new_session)
screen_open --server "$B" --session "$s"
sleep 5
stop_servers -KILL
expect "1: the screen stays and says the connection is lost" screen_says 'Connection lost'
serve
sleep 5
screen_type "CASE:plain back"
expect "1: a new server on the same port and password is joined again" screen_says 'Hello from the stand-in'
tmux kill-session -t screen

say "== 5: two servers on one database"
stop_servers
serve 4101
serve 4102
for p in 4101 4102; do (curl -sSN -u "opencode:$OPENCODE_PASSWORD" "http://127.0.0.1:$p/api/event" 2>/dev/null >"/tmp/events-$p") & done
sleep 0.5
turns() {
  B=http://127.0.0.1:$1
  local s i _
  s=$(new_session)
  echo "$s" >"/tmp/session-$1"
  for i in $(seq 15); do
    prompt "$s" "CASE:plain turn $i"
    for _ in $(seq 100); do
      (($(grep -c '"type":"session.execution.succeeded"' "/tmp/events-$1" || true) >= i)) && break
      sleep 0.1
    done
  done
}
turns 4101 &
a=$!
turns 4102 &
wait "$a" $!
for p in 4101 4102; do
  s=$(<"/tmp/session-$p")
  for q in 4101 4102; do
    say "session made on $p, read on $q: $(api "http://127.0.0.1:$q/api/session/$s/message?limit=200" | json '{t: sum(m["type"] == t for m in v["data"]) for t in ("user", "assistant")}')"
  done
done
expect "5: no server's stream names the other's session" bash -c "! grep -q \$(</tmp/session-4102) /tmp/events-4101 && ! grep -q \$(</tmp/session-4101) /tmp/events-4102"
expect "5: no database lock in the log" bash -c "! grep -qiE 'database is locked|SQLITE_BUSY' ~/.local/share/opencode/log/opencode.log"
pkill -f 'curl -sSN' || true
stop_servers
broken=0
for _ in $(seq 10); do
  rm -rf ~/.local/share/opencode
  for p in 4101 4102; do opencode serve --hostname 127.0.0.1 --port "$p" >"/tmp/serve-$p.log" 2>&1 & done
  sleep 2.5
  for p in 4101 4102; do api -f "http://127.0.0.1:$p/api/info" >/dev/null 2>&1 || broken=$((broken + 1)); done
  stop_servers
done
say "5: two first starts at once on no database, 10 rounds: $broken of 20 servers did not come up"

say "== 10: version, standalone, auth list"
opencode --version
say "10: auth list, its own server: $(opencode auth list --format json --standalone)"
say "10: auth list, keys in the environment: $(ANTHROPIC_API_KEY=sk-invented opencode auth list --format json --standalone | tr -d '\n ')"
say "10: servers left by --standalone: $(server_pids | wc -l)"
say "10: auth list without a flag: $(opencode auth list --format json)"
say "10: servers left by it: $(pgrep -af 'serve --service' || echo none)"
opencode service stop >/dev/null 2>&1 || true
serve
api -o /dev/null -X POST "$B/api/credential" -d '{"integrationID":"anthropic","label":"trial","value":{"type":"key","key":"sk-invented-not-real"}}'
say "10: auth list --server, a stored key: $(opencode auth list --format json --server "$B" | tr -d '\n ')"
say "the server hands the stored key to whoever has its password: $(api "$B/api/credential")"
say "5: with OPENCODE_DB of its own, auth list: $(OPENCODE_DB=/tmp/own.db opencode auth list --format json --standalone)"
stop_servers
s=$(new_id)
screen_open --standalone --session "$s" --prompt "'CASE:shell standalone'"
expect "10: --standalone takes --session and --prompt" screen_says 'CASE:shell standalone'
sleep 3
screen | grep -E 'Permission required|Build ·|Retrying' | head -3 || true
for p in $(pgrep -x opencode); do say "  $p parent $(awk '/^PPid/{print $2}' "/proc/$p/status") group $(ps -o pgid= "$p"): $(tr '\0' ' ' <"/proc/$p/cmdline")"; done
tmux kill-session -t screen
sleep 2
expect "10: its server ends with the screen" test -z "$(pgrep -x opencode || true)"

say "== 11: memory and start time"
mem() { awk '/^Pss:/{p=$2} /^Rss:/{r=$2} END{printf "rss %d MB, pss %d MB", r/1024, p/1024}' "/proc/$1/smaps_rollup"; }
ms() { echo $((($(date +%s%N) - $1) / 1000000)); }
times=""
for _ in 1 2 3 4 5; do
  t=$(date +%s%N); serve; times+="$(ms "$t") "; stop_servers
done
say "11: one server answers after (ms): $times"
serve
sleep 5
say "11: one, idle: $(mem "$(server_pids)")"
prompt "$(new_session)" "CASE:plain memory"
sleep 8
say "11: one, after a turn: $(mem "$(server_pids)")"
stop_servers
t=$(date +%s%N)
for p in 4101 4102 4103 4104 4105; do opencode serve --hostname 127.0.0.1 --port "$p" >"/tmp/serve-$p.log" 2>&1 & done
for p in 4101 4102 4103 4104 4105; do until api -f "http://127.0.0.1:$p/api/info" >/dev/null 2>&1; do sleep 0.05; done; done
say "11: five at once all answer after $(ms "$t") ms"
for p in 4101 4102 4103 4104 4105; do B=http://127.0.0.1:$p; prompt "$(new_session)" "CASE:plain five"; done
B=http://127.0.0.1:$port
sleep 8
for p in $(server_pids); do say "11:   $(mem "$p")"; done
say "11: five, sum of pss: $(for p in $(server_pids); do awk '/^Pss:/{print $2}' "/proc/$p/smaps_rollup"; done | awk '{s+=$1} END{print int(s/1024)}') MB"
stop_servers

say "== 12: stopping while a command runs"
for signal in TERM KILL; do
  serve
  record "stop"
  s=$(new_session)
  prompt "$s" "CASE:longshell"
  seen '"type":"permission.asked"' 1
  decide "$s" "$(request_of "$s")" '{"decision":"once"}' >/dev/null
  for _ in $(seq 50); do pgrep -f 'sleep 30[0]' >/dev/null && break; sleep 0.1; done
  p=$(server_pids)
  say "12: server group $(ps -o pgid= "$p"), command group $(ps -o pgid= "$(pgrep -f 'sleep 30[0]')")"
  lines=$(wc -l <"$file")
  t=$(date +%s%N)
  kill -"$signal" "$p"
  while kill -0 "$p" 2>/dev/null; do sleep 0.02; done
  say "12: SIG$signal, gone after $(ms "$t") ms"
  sleep 2
  say "12: command left: $(pgrep -af 'sleep 30[0]' || echo none); events sent while ending: $(($(wc -l <"$file") - lines))"
  stop_record
  serve
  sleep 2
  say "12: after a restart: active $(active) time $(info "$s" 'v["data"]["time"]') outcome $(info "$s" 'v["data"].get("outcome")')"
  stop_servers
done
rm "$out/stop.jsonl"
serve
(curl -sSN -u "opencode:$OPENCODE_PASSWORD" "$B/api/event" >/dev/null 2>&1) &
sleep 1
p=$(server_pids)
t=$(date +%s%N)
kill "$p"
while kill -0 "$p" 2>/dev/null; do sleep 0.02; done
say "12: SIGTERM, idle with a stream open: gone after $(ms "$t") ms"

wrong_password
two_on_data
totals_after_restart
config_by_environment
other_permissions
first_prompt
real_order

say "== 2: a provider that cannot be reached"
kill "$provider"
serve
record unreachable
s=$(new_session)
prompt "$s" "CASE:plain gone"
start=$SECONDS
until (($(count '"type":"session.execution.failed"') >= 1)) || ((SECONDS - start > 200)); do sleep 2; done
say "2: retries: $(count '"type":"session.retry.scheduled"'), then session.execution.failed after $((SECONDS - start)) s"
expect "2: it ends" test "$(count '"type":"session.execution.failed"')" = 1
stop_record
rm "$out/unreachable.jsonl"
stop_servers

say "$failures failed"
exit $((failures > 0))
