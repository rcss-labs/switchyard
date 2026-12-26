#!/usr/bin/env bash
# Does the app outlive the search helper under systemd --user? Run by hand; not in CI.
set -euo pipefail

usage() {
    cat <<'TEXT'
Usage: test-systemd.sh [--bus broker|daemon] [--helper PATH]

Starts a container with systemd as its first process, installs the search helper with its
D-Bus service file and a stand-in for /usr/bin/switchyard, and checks that
  1. an app started by Return is in a scope of its own and lives on when the helper has ended,
  2. when systemd refuses the scope, the helper stays as long as the app, and the app lives.
With dbus-broker both are run again with KillMode=control-group forced on the helper's unit.

  --bus broker|daemon  the session bus of the container (default: broker)
  --helper PATH        a built helper; default: a release build of this tree. It must run
                       with the image's glibc (Ubuntu 26.04).

Needs Docker 28 or newer and cgroup v2. Exit: 0 all passed, 1 a check failed, 2 no run.
TEXT
}

bus=broker
helper=
while [ $# -gt 0 ]; do
    case $1 in
        --bus) bus=${2:?--bus needs a value}; shift 2 ;;
        --helper) helper=${2:?--helper needs a path}; shift 2 ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
[ "$bus" = broker ] || [ "$bus" = daemon ] || { usage >&2; exit 2; }

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../../.." && pwd)
image=sy-launcher-systemd:26.04
box=sy-launcher-systemd-$$
name=com.rcsslabs.switchyard.Launcher

if [ -z "$helper" ]; then
    (cd "$root" && CARGO_BUILD_JOBS=4 cargo +1.94.1 build --release -p switchyard-launcher) || exit 2
    helper=${CARGO_TARGET_DIR:-$root/target}/release/switchyard-launcher
fi
[ -x "$helper" ] || { echo "no helper at $helper" >&2; exit 2; }

context=$(mktemp -d)
trap 'docker rm -f "$box" >/dev/null 2>&1 || true; rm -rf "$context"' EXIT
docker build -q -t "$image" -f "$here/test-systemd.Dockerfile" "$context" >/dev/null || exit 2
# no --privileged and no added capability: a cgroup tree of its own, writable
docker run -d --name "$box" --cgroupns=private --security-opt writable-cgroups=true \
    --tmpfs /run --tmpfs /run/lock --tmpfs /tmp:exec "$image" >/dev/null || exit 2

root_do() { docker exec -i "$box" "$@"; }
owner_do() {
    docker exec -u owner -e XDG_RUNTIME_DIR=/run/user/1000 \
        -e DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus "$box" "$@"
}
wait_for() { # wait_for SECONDS COMMAND...
    local left=$(($1 * 5))
    shift
    until "$@" >/dev/null 2>&1; do
        left=$((left - 1))
        [ "$left" -gt 0 ] || return 1
        sleep 0.2
    done
}

wait_for 30 root_do systemctl show-environment || { echo "systemd did not come up" >&2; exit 2; }
root_do install -d /usr/lib/switchyard /etc/systemd/user
docker cp -q "$helper" "$box:/usr/lib/switchyard/switchyard-launcher"
docker cp -q "$here/$name.service" "$box:/usr/share/dbus-1/services/$name.service"
root_do tee /usr/bin/switchyard >/dev/null <<'APP'
#!/bin/sh
# stands for the app; the child stands for an agent it runs
cat /proc/self/cgroup >/tmp/app.cgroup-at-start
echo $$ >/tmp/app.pid
# the real app starts its agents well after it was moved; a child of its first milliseconds
# would stay in the unit of the helper
sleep 1
sleep 600 &
echo $! >/tmp/agent.pid
wait
APP
root_do chmod 755 /usr/bin/switchyard /usr/lib/switchyard/switchyard-launcher
root_do loginctl enable-linger owner
# the dbus-broker package may have enabled itself already
if [ "$bus" = broker ]; then change=enable; else change=disable; fi
root_do systemctl --global "$change" dbus-broker.service >/dev/null 2>&1

fresh() { # a new user manager and bus, with a helper that idles out after 8 s
    root_do rm -f /tmp/app.pid /tmp/agent.pid /tmp/app.cgroup-at-start
    root_do systemctl restart user@1000.service
    wait_for 20 owner_do systemctl --user show-environment || exit 2
    owner_do systemctl --user set-environment SWITCHYARD_LAUNCHER_IDLE_MS=8000
}
helper_pid() {
    owner_do gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.GetConnectionUnixProcessID "$name" 2>/dev/null |
        sed -n 's/^(uint32 \([0-9]*\),)$/\1/p'
}
cgroup_of() { root_do cat "/proc/$1/cgroup" 2>/dev/null | sed 's/^0:://' || true; }
alive() { root_do sh -c "grep -q '^State:.[^ZX]' /proc/$1/status" 2>/dev/null; }
state() { alive "$1" && echo lives || echo ended; }

gone() { ! alive "$1"; }

failed=0
check() { # check DESCRIPTION COMMAND...
    local what=$1
    shift
    if "$@"; then echo "  ok    $what"; else echo "  FAIL  $what"; failed=1; fi
}

start_app() {
    owner_do gdbus call --session --dest "$name" --object-path /krunner \
        --method org.kde.krunner1.Run show '' >/dev/null
    # asked at once: an ended helper's unit is forgotten and would show default values
    helper_is=$(helper_pid)
    helper_cgroup=$(cgroup_of "$helper_is")
    [ -n "$helper_cgroup" ] || { echo "  the helper is gone too soon to look at" >&2; exit 2; }
    kill_mode=$(owner_do systemctl --user show -p KillMode "${helper_cgroup##*/}")
    wait_for 10 root_do test -s /tmp/app.pid || { echo "  the app did not start" >&2; exit 1; }
    app=$(root_do cat /tmp/app.pid)
    wait_for 10 root_do test -s /tmp/agent.pid || { echo "  no agent started" >&2; exit 1; }
    agent=$(root_do cat /tmp/agent.pid)
    echo "  helper  pid $helper_is in $helper_cgroup"
    echo "  app     pid $app started in $(root_do cat /tmp/app.cgroup-at-start | sed 's/^0:://')"
    echo "  app     now in $(cgroup_of "$app")"
    echo "  agent   pid $agent in $(cgroup_of "$agent")"
}
after_idle() {
    sleep 14
    echo "  after 14 s idle: helper $(state "$helper_is"), app $(state "$app"), agent $(state "$agent")"
}
in_own_scope() { [[ $(cgroup_of "$1") == */app-com.rcsslabs.switchyard-"$app".scope ]]; }

fresh
runs=$(owner_do systemctl --user show -p ExecStart --value dbus.service |
    sed 's/.*argv\[\]=\([^;]*\);.*/\1/')
echo "session bus: $runs"
[[ $runs == */dbus-"$bus"* ]] || { echo "the session bus is not dbus-$bus" >&2; exit 2; }

own_scope_case() {
    echo "case 1: Return, then the helper idles out"
    fresh
    start_app
    local unit=${helper_cgroup##*/}
    echo "  helper unit: $unit $kill_mode"
    check "the app is in a scope of its own" in_own_scope "$app"
    check "so is its agent" in_own_scope "$agent"
    after_idle
    check "the helper has ended" test "$(state "$helper_is")" = ended
    check "the app lives" alive "$app"
    check "the agent lives" alive "$agent"
}

refused_case() { # two ways: the job is queued and then fails; the request itself is refused
    local refusal drop_in=/etc/systemd/user/app-com.rcsslabs.switchyard-.scope.d
    for refusal in AssertPathExists=/nonexistent RefuseManualStart=yes; do
        echo "case 2: the scope is refused ($refusal)"
        root_do install -d "$drop_in"
        printf '[Unit]\n%s\n' "$refusal" | root_do tee "$drop_in/refuse.conf" >/dev/null
        fresh
        start_app
        check "the app has no scope" test "$(cgroup_of "$app")" = "$helper_cgroup"
        after_idle
        check "the helper stays" alive "$helper_is"
        check "the app lives" alive "$app"
        check "the agent lives" alive "$agent"
        root_do sh -c "kill $agent $app" 2>/dev/null || true
        check "the helper ends once the app has ended" wait_for 20 gone "$helper_is"
        root_do rm -r "$drop_in"
    done
}

own_scope_case
refused_case
if [ "$bus" = broker ]; then
    # dbus-broker gives its units KillMode=process, which spares the app by itself. Under
    # systemd's default, which another bus or a unit of our own could bring, it would not.
    echo "== again with KillMode=control-group forced on the helper's unit"
    root_do install -d /etc/systemd/user/dbus-.service.d
    printf '[Service]\nKillMode=control-group\n' |
        root_do tee /etc/systemd/user/dbus-.service.d/zz-kill.conf >/dev/null
    own_scope_case
    refused_case
fi

[ "$failed" = 0 ] && echo "all passed" || echo "some checks failed"
exit "$failed"
