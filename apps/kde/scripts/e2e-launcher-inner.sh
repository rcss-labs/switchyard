#!/usr/bin/env bash
# Runs inside the container of scripts/e2e-launcher.sh, as root to install and then as `builder`.
#
# Real: the service file, switchyard-launcher, switchyard-core, yard, the app, dbus-daemon, KRunner's library, git.
# Stand-ins: the two agents (scripts/fake-agent.sh), Xvfb as the screen, gdbus in KRunner's place for Run.
# The helper and the app talk to Core through a tap that writes down every request and passes the bytes on unchanged.
# What the window shows is read from a grab of it with tesseract; which agent it is on also from the app's saved view.
set -euo pipefail

src=/src

if [[ $(id -u) -eq 0 ]]; then
  # Where build-deb.sh puts them.
  install -m 0755 /target/debug/switchyard-core /target/debug/yard /usr/bin/
  install -D -m 0755 /target/debug/switchyard-launcher /usr/lib/switchyard/switchyard-launcher
  install -D -m 0644 "$src/packaging/linux/launcher/com.rcsslabs.switchyard.Launcher.service" \
    /usr/share/dbus-1/services/com.rcsslabs.switchyard.Launcher.service
  install -D -m 0644 "$src/packaging/linux/launcher/com.rcsslabs.switchyard.krunner.desktop" \
    /usr/share/krunner/dbusplugins/com.rcsslabs.switchyard.desktop
  cmake --install /build/main >/dev/null
  exec setpriv --reuid=builder --regid=builder --init-groups env HOME=/home/builder bash "$0"
fi

work="$(mktemp -d /tmp/sy-launcher.XXXXXX)"
mkdir -p "$work/home" "$work/run" "$work/data"
chmod 700 "$work" "$work/run"
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share"
export XDG_CACHE_HOME="$work/home/.cache" XDG_RUNTIME_DIR="$work/run"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$work/run/bus"
export DISPLAY=:99
core_socket="$work/run/core.sock"
tap_socket="$work/run/tap.sock"
tap_log="$work/tap.log"
step=setup
pids=()

cleanup() {
  local status=$? pid
  if [[ $status -ne 0 ]]; then
    {
      echo "--- requests of the helper and the app (tail)"; tail -15 "$tap_log" 2>/dev/null || true
      echo "--- core.log (tail)"; tail -15 "$work/core.log" 2>/dev/null || true
      echo "--- bus log, with the helper's errors (tail)"; tail -15 "$work/bus.log" 2>/dev/null || true
    } >&2
  fi
  for pid in $(app_pids) $(helper_pid) "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

pass() { echo "ok   $step: $*"; }
fail() { echo "FAIL $step: $*" >&2; exit 1; }

# wait_for <seconds> <command...>
wait_for() {
  local until=$((SECONDS + $1))
  shift
  while ! "$@" >/dev/null 2>&1; do
    ((SECONDS < until)) || return 1
    sleep 0.2
  done
}

pids_of() { local p; for p in /proc/[0-9]*; do if [[ $(readlink "$p/exe" 2>/dev/null) == "$1" ]]; then echo "${p#/proc/}"; fi; done; }
app_pids() { pids_of /usr/bin/switchyard; }
helper_pid() { pids_of /usr/lib/switchyard/switchyard-launcher; }

# rpc <method> [<params as JSON>]: asks Core itself, not through the tap; prints the result.
rpc() {
  python3 - "$core_socket" "$1" "${2:-null}" <<'PY'
import json, socket, sys
path, method, params = sys.argv[1:4]
s = socket.socket(socket.AF_UNIX)
s.settimeout(60)
s.connect(path)
request = {"jsonrpc": "2.0", "id": 1, "method": method}
if json.loads(params) is not None:
    request["params"] = json.loads(params)
s.sendall((json.dumps(request) + "\n").encode())
for line in s.makefile():
    answer = json.loads(line)
    if answer.get("id") == 1:
        if "error" in answer:
            sys.exit(f"{method}: {answer['error']}")
        print(json.dumps(answer.get("result")))
        break
PY
}
field() { python3 -c 'import json, sys; v = json.load(sys.stdin)
for key in sys.argv[1].split("."):
    v = (v or {}).get(key)
print("" if v is None else v)' "$1"; }

krunner() {
  local method=$1
  shift
  gdbus call --session --timeout 10 --dest com.rcsslabs.switchyard.Launcher --object-path /krunner --method "org.kde.krunner1.$method" "$@"
}
# match <words>: one "id|title|subtext" for each line the helper answers, in its order.
match() {
  local answer
  answer="$(krunner Match "$1")" || return 1
  python3 -c 'import re, sys
for m in re.finditer(r"\(\x27([^\x27]*)\x27, \x27([^\x27]*)\x27, \x27com\.rcsslabs\.switchyard\x27, [^{]*\{\x27subtext\x27: <\x27([^\x27]*)\x27>", sys.argv[1]):
    print("|".join(m.groups()))' "$answer"
}

# What the window says now, read from a grab of the screen.
screen_text() {
  import -window root "$work/screen.png" && convert "$work/screen.png" -colorspace gray -resize 200% "$work/ocr.png" &&
    tesseract "$work/ocr.png" - 2>/dev/null
}
screen_has() { screen_text | grep -qiF -- "$1"; }
keep_shot() { if [[ -d /shots ]]; then cp "$work/screen.png" "/shots/$1.png"; fi; }
shown_agent() { sed -n 's/^selectedAgent=//p' "$XDG_CONFIG_HOME"/*/*/view-state.ini "$XDG_CONFIG_HOME"/*/view-state.ini 2>/dev/null | head -1; }
shows_agent() { [[ $(shown_agent) == "$1" ]]; }

# Real Core, from here on.
export GIT_CONFIG_GLOBAL="$work/gitconfig"
(cd "$work" && git config --global user.email e2e@example.com && git config --global user.name e2e && git config --global init.defaultBranch main)
env SWITCHYARD_SOCKET="$core_socket" SWITCHYARD_DATA_DIR="$work/data" SWITCHYARD_SECRET_STORE=none \
  SWITCHYARD_DIRECT_TERMINAL=1 SWITCHYARD_CLAUDE="$src/scripts/fake-agent.sh" switchyard-core >"$work/core.log" 2>&1 &
core_pid=$!
pids+=("$core_pid")
wait_for 20 test -S "$core_socket" || fail "Core did not start"

new_agent() { rpc sessions.create "{\"name\": \"$1\", \"workspace\": {\"kind\": \"scratch\"}, \"agent\": \"claude\", \"host\": \"local\"}" | field id; }
waiting="$(new_agent harbor-cart)"
other="$(new_agent harbor-tidy)"
[[ -n $waiting && -n $other ]] || fail "Core did not create the agents"

# Each agent runs under the real `yard run` in a terminal of its own; the first is told to ask for permission.
cat >"$work/terminals.py" <<'PY'
import os, pty, select, sys
runs = {}
for number, session in enumerate(sys.argv[1:]):
    pid, fd = pty.fork()
    if pid == 0:
        os.execvp("yard", ["yard", "run", session])
    runs[fd] = [number, b"", False]
while runs:
    for fd in select.select(list(runs), [], [])[0]:
        try:
            data = os.read(fd, 4096)
        except OSError:
            data = b""
        if not data:
            del runs[fd]
            continue
        run = runs[fd]
        run[1] = (run[1] + data)[-4096:]
        if not run[2] and b"fake agent ready" in run[1]:
            run[2] = True
            if run[0] == 0:
                os.write(fd, b"permit git push origin main\r")
PY
SWITCHYARD_SOCKET="$core_socket" python3 "$work/terminals.py" "$waiting" "$other" >"$work/terminals.log" 2>&1 &
pids+=("$!")
asks() { [[ $(rpc sessions.get "{\"id\": \"$waiting\"}" | field question.id) != "" ]]; }
runs_live() { [[ $(rpc sessions.get "{\"id\": \"$1\"}" | field terminal) =~ ^(live|elsewhere)$ ]]; }
wait_for 60 asks || fail "the first agent does not ask: $(rpc sessions.get "{\"id\": \"$waiting\"}")"
wait_for 30 runs_live "$other" || fail "the second agent does not run: $(rpc sessions.get "{\"id\": \"$other\"}" | field terminal) $(tail -5 "$work/terminals.log")"

# The tap: "<program> <method> <params>" for every request of whoever is not this script.
cat >"$work/tap.py" <<'PY'
import json, os, socket, struct, sys, threading
listen, core, log = sys.argv[1:4]
out = open(log, "a", buffering=1)

def pump(source, sink, who):
    rest = b""
    while True:
        try:
            data = source.recv(65536)
        except OSError:
            data = b""
        if not data:
            break
        if who:
            *lines, rest = (rest + data).split(b"\n")
            for line in lines:
                request = json.loads(line)
                out.write(f"{who} {request.get('method')} {json.dumps(request.get('params'))}\n")
        sink.sendall(data)
    try:
        sink.shutdown(socket.SHUT_RDWR)
    except OSError:
        pass

server = socket.socket(socket.AF_UNIX)
server.bind(listen)
server.listen()
while True:
    client = server.accept()[0]
    pid = struct.unpack("3i", client.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
    with open(f"/proc/{pid}/comm") as f:
        who = f.read().strip()
    upstream = socket.socket(socket.AF_UNIX)
    upstream.connect(core)
    threading.Thread(target=pump, args=(client, upstream, who), daemon=True).start()
    threading.Thread(target=pump, args=(upstream, client, None), daemon=True).start()
PY
: >"$tap_log"
python3 "$work/tap.py" "$tap_socket" "$core_socket" "$tap_log" >"$work/tap.err" 2>&1 &
tap_pid=$!
pids+=("$tap_pid")
wait_for 10 test -S "$tap_socket" || fail "the tap did not start"

Xvfb "$DISPLAY" -screen 0 1600x1000x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
pids+=("$!")
wait_for 20 test -S /tmp/.X11-unix/X99 || fail "Xvfb did not start"

# What the bus starts gets the bus's environment, so this is all the helper and the app are given.
env -i HOME="$HOME" PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_CONFIG_HOME="$XDG_CONFIG_HOME" XDG_DATA_HOME="$XDG_DATA_HOME" \
  XDG_CACHE_HOME="$XDG_CACHE_HOME" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" \
  DISPLAY="$DISPLAY" QT_QPA_PLATFORM=xcb QT_QUICK_BACKEND=software SWITCHYARD_SOCKET="$tap_socket" SWITCHYARD_SECRET_STORE=none \
  dbus-daemon --session --nofork --address="$DBUS_SESSION_BUS_ADDRESS" >"$work/bus.log" 2>&1 &
pids+=("$!")
wait_for 10 test -S "$work/run/bus" || fail "the private session bus did not start"

step="1 service file"
[[ -z $(helper_pid) ]] || fail "a helper runs before the first Match"
lines="$(match harbor)" || fail "Match found no helper to start"
[[ -n $(helper_pid) ]] || fail "no /usr/lib/switchyard/switchyard-launcher after Match"
expected="ask:$waiting agent:$other questions"
got="$(cut -d'|' -f1 <<<"$lines" | xargs)"
[[ $got == "$expected" ]] || fail "lines: $lines (wanted $expected)"
pass "the first Match started the installed helper; lines: $(cut -d'|' -f2,3 <<<"$lines" | tr '|\n' ' ;')"

step="7 KRunner"
mkdir -p "$work/ask-krunner"
cat >"$work/ask-krunner/CMakeLists.txt" <<'CMAKE'
cmake_minimum_required(VERSION 3.22)
project(ask_krunner CXX)
set(CMAKE_CXX_STANDARD 17)
find_package(Qt6 REQUIRED COMPONENTS Gui)
find_package(KF6Config REQUIRED)
find_package(KF6Runner REQUIRED)
add_executable(ask-krunner main.cpp)
target_link_libraries(ask-krunner Qt6::Gui KF6::Runner)
CMAKE
cat >"$work/ask-krunner/main.cpp" <<'CPP'
// What KRunner's own manager lists for a query: it loads the runners it finds installed.
#include <KRunner/AbstractRunner>
#include <KRunner/QueryMatch>
#include <KRunner/RunnerManager>
#include <QGuiApplication>
#include <QTextStream>
#include <QTimer>

int main(int argc, char **argv)
{
    QGuiApplication app(argc, argv);
    KRunner::RunnerManager manager;
    QObject::connect(&manager, &KRunner::RunnerManager::queryFinished, &app, &QCoreApplication::quit);
    QTimer::singleShot(15000, &app, &QCoreApplication::quit);
    manager.launchQuery(app.arguments().value(1));
    app.exec();
    QTextStream out(stdout);
    for (const auto &match : manager.matches())
        out << match.runner()->id() << '|' << match.text() << '|' << match.subtext() << '\n';
}
CPP
if ! { cmake -S "$work/ask-krunner" -B "$work/ask-krunner/build" -G Ninja && cmake --build "$work/ask-krunner/build" --parallel 4; } >"$work/krunner-build.log" 2>&1; then
  tail -20 "$work/krunner-build.log" >&2
  fail "the program that asks KRunner's library did not build"
fi
listed="$(QT_QPA_PLATFORM=offscreen "$work/ask-krunner/build/ask-krunner" harbor 2>"$work/krunner.log")" || { cat "$work/krunner.log" >&2; fail "KRunner's library"; }
for title in harbor-cart harbor-tidy Questions; do
  grep -q "^com\.rcsslabs\.switchyard|$title|" <<<"$listed" || fail "KRunner lists no '$title' of ours: '$listed'; $(tail -5 "$work/krunner.log")"
done
pass "KRunner's RunnerManager loaded /usr/share/krunner/dbusplugins/com.rcsslabs.switchyard.desktop and lists our $(wc -l <<<"$listed") lines"

step="2 Run on the waiting agent"
[[ -z $(app_pids) ]] || fail "the app runs already"
krunner Run "ask:$waiting" "''" >/dev/null || fail "Run failed"
app_up() { [[ -n $(app_pids) ]]; }
wait_for 20 app_up || fail "the helper started no switchyard"
wait_for 40 shows_agent "$waiting" || fail "the app's saved view is on '$(shown_agent)', not on $waiting"
# "Show in terminal" is a button of the dropdown with the question, not of the bar above the terminal.
wait_for 30 screen_has "Show in terminal" || { keep_shot fail; fail "no question is open: $(screen_text)"; }
screen_has "git push origin main" || { keep_shot fail; fail "the open question is not the agent's: $(screen_text)"; }
keep_shot 2-at-the-question
app="$(app_pids)"
[[ $(wc -w <<<"$app") -eq 1 ]] || fail "switchyard processes: $app"
command_line="$(tr '\0' '\n' <"/proc/$app/cmdline")"
[[ $(wc -l <<<"$command_line") -eq 1 && ${command_line##*/} == switchyard ]] || fail "its command line has arguments: $command_line"
pass "the real app is up on harbor-cart with its question open; command line: $command_line"

step="3 Run on the other"
krunner Run "agent:$other" "''" >/dev/null || fail "Run failed"
wait_for 20 shows_agent "$other" || fail "the app's saved view is on '$(shown_agent)', not on $other"
# harbor-tidy has its own "Show in terminal" (it asks in its terminal), so the question of harbor-cart is what must be gone.
dropdown_gone() { local text; text="$(screen_text)" && ! grep -qiF "git push origin main" <<<"$text" && grep -qiF "harbor-tidy" <<<"$text"; }
wait_for 20 dropdown_gone || { keep_shot fail; fail "the window does not show harbor-tidy: $(screen_text)"; }
keep_shot 3-the-other-agent
[[ $(app_pids) == "$app" ]] || fail "switchyard processes: $(app_pids | xargs), wanted only $app"
pass "still the one process $app, now on harbor-tidy"

step="4 New agent"
text="fix the login of the shop"
screen_has "$text" && fail "the words are on the screen already"
lines="$(match "agent $text")" || fail "Match failed"
grep -qF "new|New agent: $text|" <<<"$lines" || fail "no New agent line: $lines"
[[ $(rpc settings.get | field suggest_workspace) == True ]] || fail "suggestions are off, so their absence would prove nothing"
# The order of KRunner on Wayland.
krunner Teardown >/dev/null || fail "Teardown failed"
krunner SetActivationToken "e2e-token" >/dev/null || fail "SetActivationToken failed"
krunner Run new "''" >/dev/null || fail "Run failed"
wait_for 30 screen_has "$text" || { keep_shot fail; fail "the form has not got the words: $(screen_text)"; }
keep_shot 4-new-agent
# The form asks for a repository 1.5 s after a change that it may send on.
sleep 4
grep -q '^switchyard sessions\.list ' "$tap_log" || fail "the tap saw nothing of the app, so it proves nothing"
if grep -E ' (sessions\.create|agents\.open|workspace\.suggest) ' "$tap_log" >&2; then fail "Core was asked to start or to suggest"; fi
pass "the form holds '$text'; no sessions.create and no workspace.suggest reached Core"

step="5 names off"
settings="$(rpc settings.get | python3 -c 'import json, sys
settings = json.load(sys.stdin)
settings["launcher"] = {"agents": False, "inbox": False}
print(json.dumps({"settings": settings}))')"
rpc settings.save "$settings" >/dev/null || fail "settings.save failed"
lines="$(match harbor)" || fail "Match failed"
[[ -z $lines ]] || fail "still lines: $lines"
lines="$(match "agent harbor")" || fail "Match failed"
got="$(cut -d'|' -f1 <<<"$lines" | xargs)"
[[ " $got " == *" new "* && $got != *agent:* && $got != *ask:* ]] || fail "lines: $lines"
pass "the next Match has no agent; after 'agent' the lines are: $got"

step="6 Core stopped"
# The tap goes too; its path now leads to Core's own socket, which Core takes away as it ends.
kill "$tap_pid"
ln -sf "$core_socket" "$tap_socket"
kill "$core_pid"
wait "$core_pid" || true
[[ ! -e $core_socket ]] || fail "Core left its socket"
lines="$(match yard)" || fail "Match failed"
[[ $lines == "show|Switchyard Core is not running|" ]] || fail "lines: $lines"
pass "'yard' gives the one line 'Switchyard Core is not running'"
