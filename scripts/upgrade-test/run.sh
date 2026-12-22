#!/usr/bin/env bash
#
# Update test of an installed Switchyard 0.1.1 to a newer .deb, in a container with systemd user
# services (Docker, privileged). Seeds settings, usage and agents in tmux with the stand-ins of
# scripts/fake-agent.sh, upgrades with apt, then lists what the owner would see.
# Differences from a real machine: no login session, the user manager runs because of linger,
# polkit answers YES by a rule, claude and codex are stand-ins.

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: run.sh --old-deb FILE --new-deb FILE [--image ubuntu:24.04|ubuntu:26.04] [--name NAME] [--keep]

  --old-deb FILE  the released 0.1.1 package (gh release download v0.1.1 -p 'switchyard-*_arm64.deb')
  --new-deb FILE  the package built from this tree (packaging/linux/build-deb-container.sh)
  --keep          leave the container running (docker rm -f NAME removes it)

Exit codes: 0 all checks passed, 1 a check failed, 2 usage error
USAGE
}
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
old='' new='' image=ubuntu:24.04 name=sy-upgrade-test keep=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --old-deb) old=${2:?}; shift 2 ;;
        --new-deb) new=${2:?}; shift 2 ;;
        --image) image=${2:?}; shift 2 ;;
        --name) name=${2:?}; shift 2 ;;
        --keep) keep=true; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ -f $old && -f $new ]] || { usage >&2; exit 2; }

fail=0
check() { if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; fail=1; fi; }
dxr() { docker exec "$name" "$@"; }
dx() { docker exec -u tester -e HOME=/home/tester -e XDG_RUNTIME_DIR=/run/user/1000 -w /home/tester "$name" "$@"; }

docker build -q -t sy-upgrade-base --build-arg "BASE=$image" "$here" >/dev/null
docker rm -f "$name" >/dev/null 2>&1 || true
docker run -d --name "$name" --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw \
    --tmpfs /run --tmpfs /run/lock sy-upgrade-base >/dev/null
$keep || trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT
for _ in $(seq 1 30); do [[ "$(docker exec "$name" systemctl is-system-running 2>/dev/null)" == running ]] && break; sleep 1; done
dxr loginctl enable-linger tester
for _ in $(seq 1 30); do dx systemctl --user is-system-running >/dev/null 2>&1 && break; sleep 1; done
dxr mkdir -p /opt/up /etc/polkit-1/rules.d
docker cp "$here/container/." "$name:/opt/up/"
git -C "$repo" show v0.1.1:scripts/fake-agent.sh | docker exec -i "$name" tee /opt/up/fake-old.sh >/dev/null
docker cp "$repo/scripts/fake-agent.sh" "$name:/opt/up/fake-new.sh"
docker cp "$old" "$name:/root/old.deb"; docker cp "$new" "$name:/root/new.deb"
dxr bash -c 'echo '"'"'polkit.addRule(function(a) { if (a.id == "com.rcsslabs.switchyard.update") return polkit.Result.YES; });'"'"' >/etc/polkit-1/rules.d/10-update-test.rules; echo old >/opt/up/mode; chmod -R a+rX /opt/up; chmod +x /opt/up/*; apt-get update -q >/dev/null 2>&1; apt-get install -y -q /root/old.deb >/dev/null 2>&1'
dx bash -c 'mkdir -p ~/.config/systemd/user/switchyard-core.service.d; printf "[Service]\nEnvironment=SWITCHYARD_SECRET_STORE=none\n" > ~/.config/systemd/user/switchyard-core.service.d/test.conf; systemctl --user daemon-reload; systemctl --user restart switchyard-core; sleep 3'
dx bash /opt/up/seed-old.sh
dx bash /opt/up/snap.sh /home/tester/before

dxr bash -c 'echo new >/opt/up/mode; apt-get install -y /root/new.deb >/dev/null 2>&1'
sleep 10
dx bash /opt/up/snap.sh /home/tester/after

check "Core is the new version" 'dx grep -q 0.1.2 after/ping.json'
check "settings kept" 'dx bash -c "diff <(grep -v suggest_workspace after/settings.json | sed \"s/,\$//\") <(sed \"s/,\$//\" before/settings.json) >/dev/null"'
check "usage kept" 'dx bash -c "[[ \$(grep -c input_tokens before/usage.json) == \$(grep -c input_tokens after/usage.json) ]]"'
check "no old tmux server of Switchyard" '! dx pgrep -f "tmux -S /home/tester/.local/share/switchyard"'
check "the owner's own tmux is untouched" 'dx tmux has-session -t owner-own'
check "the old agents are interrupted by the update" '[[ $(dx grep -c "cause= update" after/sessions.txt) == 4 ]]'
check "the finished agent stays finished" 'dx grep -q "^finished-claude done" after/sessions.txt'
check "the package no longer needs tmux" '! dxr dpkg-deb -f /root/new.deb Depends | grep -q tmux'
check "tmux is still installed" 'dxr dpkg -s tmux >/dev/null'
dx bash -c 'nohup python3 /opt/up/client.py ~/client.log auto >/dev/null 2>&1 &'
sleep 15
check "each conversation runs once, as a resume" '[[ $(dx bash -c "ps -eo args | grep -E \"fake-new.sh --resume|opt/up/codex\" | grep -v grep | wc -l") == 4 ]]'
exit $fail
