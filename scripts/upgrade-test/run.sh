#!/usr/bin/env bash
#
# Update test of an installed Switchyard (the released OLD version, 0.1.2 by default) to the version of
# this tree, in containers with systemd user services (Docker, privileged), for one desktop. It builds
# or fetches the packages it needs, and runs two scenarios, each in its own container:
#   apt    the released OLD .deb is installed, agents run, the new .deb goes over it with apt, then
#          the old .deb goes back over it (what is lost)
#   inapp  OLD built from its tag with a test key and a local release server is updated through its own
#          "Update now" (updates.install with stop_agents), the way the app does it
# Settings, usage history, agents, extra folders and approvals are seeded before and read after.
# The agents run in the terminals of a stand-in for the app (container/client.py), claude and codex are
# stand-ins (container/claude, scripts/fake-agent.sh). Differences from a real machine: no login
# session, the user manager runs because of linger, polkit answers YES by a rule.
#
# One command:  scripts/upgrade-test/run.sh --desktop gnome     (kde: Ubuntu 26.04, else 24.04)

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: run.sh --desktop gnome|kde [--old-version X.Y.Z] [--only apt|inapp] [--old-deb FILE] [--new-deb FILE]
              [--testkey-deb FILE] [--image IMAGE] [--name NAME] [--keep]

  --desktop D        gnome (Ubuntu 24.04) or kde (Ubuntu 26.04); arm64 packages
  --old-version V    the released version to update from (default 0.1.2); fetched with gh
  --new-deb FILE     the package of this tree (default: built with packaging/linux/build-deb-container.sh)
  --old-deb FILE     the released package of V (default: gh release download)
  --testkey-deb FILE the package of V built with the test key (default: built from the tag v<V>)
  --only SCENARIO    run only apt or inapp
  --keep             leave the containers running (docker rm -f NAME-apt NAME-inapp removes them)

Packages are kept in target/upgrade-test/ and reused. Exit codes: 0 all checks passed, 1 a check
failed, 2 usage error
USAGE
}
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
desktop='' oldv=0.1.2 only='' old='' new='' testkey='' image='' name=sy-upgrade-test keep=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --desktop) desktop=${2:?}; shift 2 ;;
        --old-version) oldv=${2:?}; shift 2 ;;
        --only) only=${2:?}; shift 2 ;;
        --old-deb) old=${2:?}; shift 2 ;;
        --new-deb) new=${2:?}; shift 2 ;;
        --testkey-deb) testkey=${2:?}; shift 2 ;;
        --image) image=${2:?}; shift 2 ;;
        --name) name=${2:?}; shift 2 ;;
        --keep) keep=true; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ $desktop == gnome || $desktop == kde ]] || { usage >&2; exit 2; }
[[ -z $only || $only == apt || $only == inapp ]] || { usage >&2; exit 2; }
[[ -n $image ]] || { [[ $desktop == kde ]] && image=ubuntu:26.04 || image=ubuntu:24.04; }
arch=arm64
newv="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml")"
cache="$repo/target/upgrade-test"
mkdir -p "$cache"

docker build -q -t sy-upgrade-base --build-arg "BASE=$image" "$here" >/dev/null

# --- packages ---------------------------------------------------------------------------------------
if [[ -z $new ]]; then
    echo "---- building $newv for $desktop"
    "$repo/packaging/linux/build-deb-container.sh" --desktop "$desktop" --arch $arch --output "$cache/new-$desktop" >&2
    new="$cache/new-$desktop/switchyard-${desktop}_${newv}_$arch.deb"
fi
if [[ -z $old && $only != inapp ]]; then
    old="$cache/switchyard-${desktop}_${oldv}_$arch.deb"
    [[ -f $old ]] || gh release download "v$oldv" -R rcss-labs/switchyard -p "$(basename "$old")" -D "$cache"
fi
key="$cache/key.pem"
if [[ ! -f $key ]]; then
    docker run --rm -v "$cache:/k" sy-upgrade-base openssl genpkey -algorithm ed25519 -out /k/key.pem
fi
pubkey="$(docker run --rm -v "$cache:/k:ro" sy-upgrade-base bash -c 'openssl pkey -in /k/key.pem -pubout -outform DER | tail -c 32 | base64')"
if [[ -z $testkey && $only != apt ]]; then
    testkey="$cache/testkey-$desktop/switchyard-${desktop}_${oldv}_$arch.deb"
    if [[ ! -f $testkey ]]; then
        echo "---- building $oldv from its tag with a test key"
        src="$cache/src-v$oldv"; rm -rf "$src"; mkdir -p "$src"
        git -C "$repo" archive "v$oldv" | tar -x -C "$src"
        (cd "$src" && SWITCHYARD_UPDATE_URL=http://127.0.0.1:8765 SWITCHYARD_UPDATE_PUBLIC_KEY="$pubkey" \
            packaging/linux/build-deb-container.sh --desktop "$desktop" --arch $arch --output "$cache/testkey-$desktop") >&2
        rm -rf "$src"
    fi
fi

fail=0
check() { if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; fail=1; fi; }
note() { echo "---- $*"; }

# --- one scenario -----------------------------------------------------------------------------------
scenario() {
    local mode=$1 from=$2 c="$name-$1"
    dxr() { docker exec "$c" "$@"; }
    dx() { docker exec -u tester -e HOME=/home/tester -e XDG_RUNTIME_DIR=/run/user/1000 -w /home/tester "$c" "$@"; }
    note "scenario $mode: $oldv -> $newv on $image ($desktop)"
    docker rm -f "$c" >/dev/null 2>&1 || true
    docker run -d --name "$c" --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw \
        --tmpfs /run --tmpfs /run/lock sy-upgrade-base >/dev/null
    $keep || trap 'docker rm -f "$name-apt" "$name-inapp" >/dev/null 2>&1 || true' EXIT
    for _ in $(seq 1 30); do [[ "$(docker exec "$c" systemctl is-system-running 2>/dev/null)" == running ]] && break; sleep 1; done
    dxr loginctl enable-linger tester
    for _ in $(seq 1 30); do dx systemctl --user is-system-running >/dev/null 2>&1 && break; sleep 1; done
    dxr mkdir -p /opt/up /etc/polkit-1/rules.d /srv/site
    docker cp "$here/container/." "$c:/opt/up/"
    docker cp "$repo/scripts/fake-agent.sh" "$c:/opt/up/fake-agent.sh"
    docker cp "$from" "$c:/root/old.deb"; docker cp "$new" "$c:/root/new.deb"
    [[ -z $old ]] || docker cp "$old" "$c:/root/released.deb"
    dxr bash -c 'echo '"'"'polkit.addRule(function(a) { if (a.id == "com.rcsslabs.switchyard.update") return polkit.Result.YES; });'"'"' >/etc/polkit-1/rules.d/10-update-test.rules; chmod -R a+rX /opt/up; chmod +x /opt/up/*; apt-get update -q >/dev/null 2>&1; apt-get install -y -q /root/old.deb >/dev/null 2>&1; systemctl reload dbus; systemctl restart polkit'
    dx bash -c 'mkdir -p ~/.config/systemd/user/switchyard-core.service.d; printf "[Service]\nEnvironment=SWITCHYARD_SECRET_STORE=none\n" > ~/.config/systemd/user/switchyard-core.service.d/test.conf; systemctl --user daemon-reload; systemctl --user restart switchyard-core; sleep 3'
    check "[$mode] Core answers as $oldv before the update" "dx python3 /opt/up/rpc.py system.ping | grep -q '\"$oldv\"'"
    dx bash -c 'nohup python3 /opt/up/client.py ~/client.log >/dev/null 2>&1 &'
    sleep 2
    dx bash /opt/up/seed.sh
    dx bash /opt/up/snap.sh /home/tester/before
    check "[$mode] before: five agents live, one finished" '[[ $(dx grep -c "term= live" before/sessions.txt) == 5 && $(dx grep -c "^finished-claude done" before/sessions.txt) == 1 ]]'
    dx bash -c 'wc -l < ~/claude-starts.log > ~/starts-mark'
    if [[ $mode == inapp ]]; then
        # the release server of the test: the new package, signed with the test key
        dxr bash -c "mkdir -p /srv/site/latest/download /srv/site/download/v$newv; cp /root/new.deb /srv/site/download/v$newv/switchyard-${desktop}_${newv}_$arch.deb
            cd /srv/site/download/v$newv; for n in Switchyard-$newv.pkg switchyard-gnome_${newv}_amd64.deb switchyard-kde_${newv}_amd64.deb switchyard-gnome_${newv}_arm64.deb switchyard-kde_${newv}_arm64.deb; do [ -e \$n ] || echo placeholder > \$n; done"
        docker cp "$key" "$c:/root/key.pem"; docker cp "$repo/packaging/release/make-manifest.sh" "$c:/root/"
        dxr bash -c "cd /srv/site/download/v$newv && bash /root/make-manifest.sh --version $newv --dir . --key /root/key.pem && cp update.json update.json.sig /srv/site/latest/download/ && chmod -R a+rX /srv/site"
        docker exec -d "$c" python3 -m http.server 8765 --bind 127.0.0.1 --directory /srv/site
        sleep 1
        # the stand-in app opens no terminals until told, so that the interruption can be read first
        dx touch client-hold
        dx python3 -u /opt/up/inapp.py "$newv" stop_agents >"$cache/inapp-$desktop.log" 2>&1 || true
        sed 's/^/    /' "$cache/inapp-$desktop.log"
        sleep 5
    else
        dxr bash -c 'apt-get install -y /root/new.deb >/dev/null 2>&1'
        sleep 12
    fi
    dx bash /opt/up/snap.sh /home/tester/after
    if [[ $mode == inapp ]]; then
        dx bash -c 'rm -f ~/client-hold; python3 /opt/up/ctl.py "*" go'
        for _ in $(seq 1 30); do [[ $(dx bash -c 'ps -eo args | grep -E "fake-agent.sh --resume|opt/up/codex" | grep -v grep | wc -l') == 5 ]] && break; sleep 3; done
        sleep 5
        dx bash /opt/up/snap.sh /home/tester/resumed
    fi
    after_checks "$mode"
    if [[ $mode == apt ]]; then
        # a new agent, then back to the released package
        dx bash -c 'yard new --json --scratch --no-plan-first --name new-claude --agent claude >/dev/null; yard new --json --scratch --no-plan-first --name new-codex --agent codex >/dev/null'
        sleep 8
        dx bash /opt/up/snap.sh /home/tester/new
        new_checks
        dxr bash -c 'apt-get install -y --allow-downgrades /root/released.deb >/dev/null 2>&1'
        sleep 12
        dx bash /opt/up/snap.sh /home/tester/back
        back_checks
    else
        dx bash -c 'yard new --json --scratch --no-plan-first --name new-claude --agent claude >/dev/null; yard new --json --scratch --no-plan-first --name new-codex --agent codex >/dev/null'
        sleep 8
        dx bash /opt/up/snap.sh /home/tester/new
        new_checks
    fi
    if $keep; then echo "containers $c kept"; fi
}

after_checks() {
    local mode=$1
    check "[$mode] Core answers as $newv" "dx grep -q '\"$newv\"' after/ping.json"
    check "[$mode] settings kept (every value as before)" 'dx python3 /opt/up/compare.py settings before/settings.json after/settings.json'
    check "[$mode] the setting remote_control is on" 'dx python3 /opt/up/compare.py remote-control-on after/settings.json'
    check "[$mode] usage history kept (both records, same numbers)" 'dx python3 /opt/up/compare.py usage before/usage.json after/usage.json'
    check "[$mode] the same six agents, the finished one still finished" '[[ "$(dx cut -d" " -f1 before/sessions.txt | tr "\n" " ")" == "$(dx cut -d" " -f1 after/sessions.txt | tr "\n" " ")" ]] && dx grep -q "^finished-claude done" after/sessions.txt'
    check "[$mode] the extra folder of an agent is kept" 'dx grep -q "^folder-claude .* extra= /home/tester/extra-folder" after/sessions.txt'
    check "[$mode] approvals kept: the decided one as it was" '[[ "$(dx grep decided.example after/approvals.txt)" == "$(dx grep decided.example before/approvals.txt)" && -n "$(dx grep "decision= once" after/approvals.txt)" ]]'
    if [[ $mode == apt ]]; then
        check "[$mode] approvals kept: the open one is still open (its agent was not stopped)" '[[ "$(dx grep upgrade.example after/approvals.txt)" == "$(dx grep upgrade.example before/approvals.txt)" ]]'
    else
        check "[$mode] approvals: the open one is closed as denied by the stop (its agent was ended, as documented)" 'dx grep -q "decision= deny .*upgrade.example" after/approvals.txt'
    fi
    check "[$mode] agents from before the update have remote_control off" '[[ $(dx grep -c "rc= False" after/sessions.txt) == 6 ]]'
    check "[$mode] machine.status answers with docker for the owner" 'dx python3 /opt/up/compare.py docker after/machine.json'
    if [[ $1 == inapp ]]; then
        check "[$mode] the agents that were live are interrupted with cause update (five, none from the finished one)" '[[ $(dx grep -c "cause= update" after/sessions.txt) == 5 ]] && ! dx grep -q "^finished-claude.*cause= update" after/sessions.txt'
        check "[$mode] the agents in a turn (working, waiting for an answer, running an allowed command) were working, the idle ones not" '[[ $(dx grep -E "^(approval|working|idle)-claude .*was_working= True" after/sessions.txt | wc -l) -eq 3 && $(dx grep -E "^(idle-codex|folder-claude) .* was_working= False" after/sessions.txt | wc -l) -eq 2 ]]'
        check "[$mode] each conversation runs again once, as a resume, without --remote-control" '[[ $(dx bash -c "tail -n +\$((\$(cat ~/starts-mark)+1)) ~/claude-starts.log | grep -c -e --resume") == 4 && $(dx bash -c "tail -n +\$((\$(cat ~/starts-mark)+1)) ~/claude-starts.log | grep -e --resume | grep -c -e --remote-control || true") == 0 && $(dx bash -c "ps -eo args | grep -E \"fake-agent.sh --resume|opt/up/codex\" | grep -v grep | wc -l") == 5 ]]'
        check "[$mode] the finished agent is not started" '! dx grep -q "^finished-claude.*term= live" resumed/sessions.txt'
    else
        dx bash -c 'ps -eo pid,args | grep -E "fake-agent|opt/up/codex" | grep -v grep' >"$cache/apt-agents-$desktop.txt" || true
        echo "     info: agents after the apt update: $(dx grep -c 'term= live' after/sessions.txt) live, $(dx grep -c 'cause= update' after/sessions.txt) interrupted by update"
        check "[$mode] no conversation runs twice" '[[ -z "$(dx bash -c "ps -eo args | grep -E \"fake-agent.sh\" | grep -v grep | grep -o -E \"(--session-id|--resume) [0-9a-f-]+\" | awk \"{print \\\$2}\" | sort | uniq -d")" ]]'
    fi
}
new_checks() {
    check "[new] a new Claude agent starts with --remote-control and says so" '[[ $(dx grep "^new-claude" new/sessions.txt | grep -c "rc= True") == 1 ]] && dx bash -c "tail -n +\$((\$(cat ~/starts-mark)+1)) ~/claude-starts.log | grep -e --session-id | grep -c -e --remote-control" | grep -q "^1$"'
    check "[new] a new Codex agent has it off" 'dx grep -q "^new-codex .* rc= False" new/sessions.txt'
}
back_checks() {
    check "[back] the old version starts again and answers as $oldv" "dx grep -q '\"$oldv\"' back/ping.json"
    echo "     info: after going back to $oldv, sessions: $(dx bash -c 'wc -l < back/sessions.txt') (were $(dx bash -c 'wc -l < new/sessions.txt')); usage records: $(dx grep -c input_tokens back/usage.json); approvals: $(dx bash -c 'wc -l < back/approvals.txt')"
    check "[back] it reads its data: the six agents and settings are there" '[[ $(dx grep -c -E "^(finished|idle|working|approval|folder)-" back/sessions.txt) -ge 5 ]] && dx grep -q 77 back/settings.json'
    diff <(dx python3 /opt/up/compare.py keys new/settings.json) <(dx python3 /opt/up/compare.py keys back/settings.json) | sed 's/^/     lost setting: /' || true
    diff <(dx cut -d' ' -f1 new/sessions.txt) <(dx cut -d' ' -f1 back/sessions.txt) | sed 's/^/     agents: /' || true
}

[[ $only == inapp ]] || scenario apt "$old"
[[ $only == apt ]] || scenario inapp "$testkey"
exit $fail
