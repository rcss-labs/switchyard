#!/usr/bin/env bash
#
# Update test of an installed Switchyard (the released OLD version, 0.1.2 by default) to the version of
# this tree, on a Mac, in a virtual machine only: tart, cloned from the CI image, started like
# scripts/mac-runner.sh does it (no window, no sound, no clipboard, softnet, which keeps it off this Mac
# and its network). Two scenarios, one after the other, each from a clean machine:
#   installer  the released OLD package, agents running (stand-ins in the terminals of a stand-in for
#              the app, guest/client.py), the new package over it with Installer; then the old
#              package over the new one (what is lost)
#   helper     the same, but the new package goes through the update helper of OLD, built from its
#              tag with a test key, after runs.stop_all as the app's "Update now" does it
# Settings, usage history, agents, extra folders and approvals are seeded before and read after.
# Then packaging/release/test-update.sh (only with --src), the installer scripts, the removal.
#
# What differs from a real Mac: Gatekeeper is off in the image, claude and codex are stand-ins, the
# window of the app is not used (the terminals are a stand-in: this is a test of Core, the helper
# and the package, not of the app's windows).
#
# One command:  scripts/upgrade-test/mac/run-mac.sh

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: run-mac.sh [--old-version X.Y.Z] [--old-pkg FILE] [--new-pkg FILE] [--helper-old DIR] [--src DIR]
                  [--image NAME] [--name NAME] [--keep]

  --old-version V  the released version to update from (default 0.1.2); fetched with gh
  --old-pkg FILE   the released package of V (default: gh release download)
  --new-pkg FILE   the package of this tree (default: packaging/macos/build-pkg.sh)
  --helper-old DIR the update helper of V built with a test key (switchyard-update-helper) and
                   release/ with update.json(.sig) of the new package signed with that key
                   (default: built from the tag v<V> and signed here, in target/upgrade-test/)
  --src DIR        this tree, with apps/macos/.build/debug/Switchyard built; then
                   packaging/release/test-update.sh runs too (needs a built app: skipped without)
  --image NAME     the local tart image to clone (default: switchyard-ci)
  --name NAME      the name of the machine (default: sy-macup-013); only this machine is deleted
  --keep           leave the machine (running) when done; tart delete NAME removes it

Starts only when at most one other virtual machine runs (macOS allows two, CI needs them; it waits up to
WAIT_MINUTES, default 60, for that), and stops
the machine at once when a job waits for the Mac runner because of it. Never touches this Mac.
Output: one PASS or FAIL line per check, logs in ./macup-out/ (override with OUT=DIR).

Exit codes: 0 all checks passed, 1 a check failed, 2 usage error, 3 a machine is not free
USAGE
}
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
oldv=0.1.2 old='' new='' helper_old='' src='' image=switchyard-ci name=sy-macup-013 keep=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --old-version) oldv=${2:?}; shift 2 ;;
        --old-pkg) old=${2:?}; shift 2 ;;
        --new-pkg) new=${2:?}; shift 2 ;;
        --helper-old) helper_old=${2:?}; shift 2 ;;
        --src) src=${2:?}; shift 2 ;;
        --image) image=${2:?}; shift 2 ;;
        --name) name=${2:?}; shift 2 ;;
        --keep) keep=true; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
newv="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml")"
cache="$repo/target/upgrade-test"
mkdir -p "$cache"
out="${OUT:-$PWD/macup-out}"
mkdir -p "$out"
tmp="$(mktemp -d)"
fail=0
check() { if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; fail=1; fi; }
note() { echo "---- $*"; }

# --- packages: built or fetched here, before a machine exists -----------------------------------------------
export PATH="/opt/homebrew/opt/openssl@3/bin:$PATH"
if [[ -z $old ]]; then
    old="$cache/Switchyard-$oldv.pkg"
    [[ -f $old ]] || gh release download "v$oldv" -R rcss-labs/switchyard -p "Switchyard-$oldv.pkg" -D "$cache"
fi
if [[ -z $new ]]; then
    note "building $newv"
    "$repo/packaging/macos/build-pkg.sh" --output "$cache/new-mac" >&2
    new="$cache/new-mac/Switchyard-$newv.pkg"
fi
if [[ -z $helper_old ]]; then
    helper_old="$cache/helper-$oldv"
    note "building the update helper of $oldv with a test key, and the release it offers"
    [[ -f $cache/key.pem ]] || openssl genpkey -algorithm ed25519 -out "$cache/key.pem"
    pubkey="$(openssl pkey -in "$cache/key.pem" -pubout -outform DER | tail -c 32 | base64)"
    if [[ ! -x $helper_old/switchyard-update-helper ]]; then
        osrc="$cache/src-v$oldv"; rm -rf "$osrc"; mkdir -p "$osrc" "$helper_old"
        git -C "$repo" archive "v$oldv" | tar -x -C "$osrc"
        (cd "$osrc" && SWITCHYARD_UPDATE_PUBLIC_KEY="$pubkey" cargo build --release --locked -p switchyard-update) >&2
        cp "$osrc/target/release/switchyard-update-helper" "$helper_old/"
        rm -rf "$osrc"
    fi
    rel="$helper_old/release"; rm -rf "$rel"; mkdir -p "$rel"
    cp "$new" "$rel/Switchyard-$newv.pkg"
    for n in switchyard-{gnome,kde}_${newv}_{amd64,arm64}.deb; do echo placeholder >"$rel/$n"; done
    "$repo/packaging/release/make-manifest.sh" --version "$newv" --dir "$rel" --key "$cache/key.pem" >&2
fi
[[ -f $old && -f $new && -x $helper_old/switchyard-update-helper ]] || { usage >&2; exit 2; }

# At most two virtual Macs run at once, and CI needs them.
running_others() { tart list --source local | awk -v me="$name" '$NF == "running" && $2 != me' | wc -l | tr -d ' '; }
# It waits (WAIT_MINUTES, default 60) for a place, and gives up with 3.
for _ in $(seq 1 $((${WAIT_MINUTES:-60} * 2))); do
    (($(running_others) > 1)) || break
    echo "run-mac.sh: two other machines run; CI needs them; waiting" >&2
    sleep 30
done
if (($(running_others) > 1)); then echo "run-mac.sh: no free place for a machine" >&2; exit 3; fi

vm() { tart exec "$name" bash -c "$1"; }
# Over ssh the commands are children of sshd, which the image allows to click and to take pictures.
vmgui() { ssh -i "$tmp/key" -o IdentitiesOnly=yes -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no -o LogLevel=ERROR "admin@$(tart ip "$name")" "$1"; }
# Files go over ssh: tart exec drops a long input ("Transport became inactive").
send() { tar cf - -C "$1" . | vmgui "mkdir -p '$2' && tar xf - -C '$2'"; }
core_version() { vm 'python3 ~/up/rpc.py system.ping 2>/dev/null | python3 -c "import json,sys; print(json.load(sys.stdin)[\"version\"])"' 2>/dev/null || true; }
wait_core() { for _ in $(seq 1 60); do [[ "$(core_version)" == "$1" ]] && return 0; sleep 2; done; return 1; }
# A job that waits for our runner because of this machine: stop at once.
ci_waits() { [[ $(gh api 'repos/rcss-labs/switchyard/actions/runs?status=queued' --jq '.total_count' 2>/dev/null || echo 0) -gt 0 ]]; }
# A program that keeps running after the command that started it has ended.
vmdetach() { vm "python3 -c 'import subprocess,sys; subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)' $1"; }

# shellcheck disable=SC2329 # called by the trap
cleanup() {
    local code=$?
    if ! $keep; then
        tart stop --timeout 5 "$name" >/dev/null 2>&1 || true
        [[ -z ${vmpid:-} ]] || wait "$vmpid" 2>/dev/null || true
        tart delete "$name" >/dev/null 2>&1 || true
        echo "machine $name deleted"
    fi
    rm -rf "$tmp"
    exit $code
}
trap cleanup EXIT

note "start $name from $image"
tart list --source local --quiet | grep -qx "$name" && { echo "run-mac.sh: $name exists" >&2; exit 3; }
tart clone "$image" "$name"
tart set "$name" --cpu "${MAC_RUNNER_CPUS:-6}" --memory "${MAC_RUNNER_MEMORY_MB:-8192}" --random-mac
softnet=--net-softnet
[[ -u $(readlink -f "$(command -v softnet)") ]] || { echo "run-mac.sh: softnet is not set up (see scripts/mac-runner.sh --help)" >&2; exit 3; }
tart run --no-graphics --no-audio --no-clipboard $softnet "$name" >"$tmp/vm.log" 2>&1 &
vmpid=$!
for _ in $(seq 1 90); do tart exec "$name" true >/dev/null 2>&1 && break; sleep 2; done
# Nothing is installed on a machine that is not a throwaway one.
vm '[[ -e /etc/switchyard-throwaway-vm && $(sysctl -n kern.hv_vmm_present) == 1 ]]' || { echo "run-mac.sh: not a throwaway machine" >&2; exit 3; }
ssh-keygen -q -t ed25519 -N '' -f "$tmp/key"
vm 'mkdir -p ~/.ssh ~/pkgs; chmod 700 ~/.ssh'
tart exec -i "$name" bash -c 'cat >> ~/.ssh/authorized_keys; chmod 600 ~/.ssh/authorized_keys' <"$tmp/key.pub"
vmgui true
send "$here/guest" /Users/admin/up
vmgui 'cat > ~/up/fake-agent.sh' <"$here/../../fake-agent.sh"
vmgui 'cat > ~/pkgs/old.pkg' <"$old"
vmgui 'cat > ~/pkgs/new.pkg' <"$new"
send "$helper_old" /Users/admin/hold
vm 'chmod +x ~/up/* ~/hold/switchyard-update-helper'

# Starts from nothing: the owner's data of an earlier scenario is moved aside.
reset_machine() {
    vm 'launchctl bootout gui/$(id -u)/com.rcsslabs.switchyard.core 2>/dev/null; pkill -x Switchyard; pkill -f "[c]lient.py"; pkill -f "[y]ard run"; pkill -f "[f]ake-"; pkill -f "up/[c]odex"; sleep 3
        d="$HOME/Library/Application Support"; if [ -e "$d/Switchyard" ]; then /bin/mv "$d/Switchyard" "$d/Switchyard.kept-$(date +%s)"; fi; /bin/rm -rf ~/.claude/projects ~/sy-scratch ~/extra-folder ~/term-*.out ~/claude-starts.log ~/client-hold ~/before ~/after ~/resumed ~/new ~/back; true'
}
seed_old() {   # installs the old package, starts the stand-in app, seeds
    vm 'sudo installer -pkg ~/pkgs/old.pkg -target / >/dev/null'
    wait_core "$oldv" || { echo "Core $oldv did not start"; exit 1; }
    check "[$1] Core answers as $oldv before the update" '[[ "$(core_version)" == "$oldv" ]]'
    vmdetach 'python3 ~/up/client.py ~/client.log'
    sleep 3
    vm 'cd ~ && bash ~/up/seed.sh' | tail -2
    vm 'cd ~ && bash ~/up/snap.sh ~/before'
    check "[$1] before: five agents live, one finished" '[[ $(vm "grep -c \"term= live\" ~/before/sessions.txt") == 5 && $(vm "grep -c \"^finished-claude done\" ~/before/sessions.txt") == 1 ]]'
}
after_checks() {   # MODE: what the owner sees after the update (snapshot ~/after)
    local mode=$1
    check "[$mode] Core answers as $newv" '[[ "$(core_version)" == "$newv" ]]'
    check "[$mode] Core runs from launchd as a new process" '[[ $(vm "grep -c \"state = running\" ~/after/launchd.txt") == 1 ]]'
    check "[$mode] settings kept (every value as before)" 'vm "python3 ~/up/compare.py settings ~/before/settings.json ~/after/settings.json"'
    check "[$mode] the setting remote_control is on" 'vm "python3 ~/up/compare.py remote-control-on ~/after/settings.json"'
    check "[$mode] usage history kept (both records, same numbers)" 'vm "python3 ~/up/compare.py usage ~/before/usage.json ~/after/usage.json"'
    check "[$mode] the same six agents, the finished one still finished" '[[ "$(vm "cut -d\" \" -f1 ~/before/sessions.txt | tr \"\\n\" \" \"")" == "$(vm "cut -d\" \" -f1 ~/after/sessions.txt | tr \"\\n\" \" \"")" ]] && vm "grep -q \"^finished-claude done\" ~/after/sessions.txt"'
    check "[$mode] the extra folder of an agent is kept" 'vm "grep -q \"^folder-claude .* extra= .*/extra-folder\" ~/after/sessions.txt"'
    check "[$mode] approvals kept: the decided one as it was" '[[ "$(vm "grep decided.example ~/after/approvals.txt")" == "$(vm "grep decided.example ~/before/approvals.txt")" && -n "$(vm "grep \"decision= once\" ~/after/approvals.txt")" ]]'
    if [[ $mode == installer ]]; then
        check "[$mode] approvals kept: the open one is still open (its agent was not stopped)" '[[ "$(vm "grep upgrade.example ~/after/approvals.txt")" == "$(vm "grep upgrade.example ~/before/approvals.txt")" ]]'
    else
        check "[$mode] approvals: the open one is closed as denied by the stop (its agent was ended, as documented)" 'vm "grep -q \"decision= deny .*upgrade.example\" ~/after/approvals.txt"'
    fi
    check "[$mode] agents from before the update have remote_control off" '[[ $(vm "grep -c \"rc= False\" ~/after/sessions.txt") == 6 ]]'
    check "[$mode] machine.status answers with docker for the owner" 'vm "python3 ~/up/compare.py docker ~/after/machine.json"'
    if [[ $mode == helper ]]; then
        check "[$mode] the agents that were live are interrupted with cause update (five, none from the finished one)" '[[ $(vm "grep -c \"cause= update\" ~/after/sessions.txt") == 5 ]] && ! vm "grep -q \"^finished-claude.*cause= update\" ~/after/sessions.txt"'
        check "[$mode] the agents in a turn (working, waiting for an answer, running an allowed command) were working, the idle ones not" '[[ $(vm "grep -E \"^(approval|working|idle)-claude .*was_working= True\" ~/after/sessions.txt | wc -l") -eq 3 && $(vm "grep -E \"^(idle-codex|folder-claude) .* was_working= False\" ~/after/sessions.txt | wc -l") -eq 2 ]]'
        check "[$mode] each conversation runs again once, as a resume, without --remote-control" '[[ $(vm "tail -n +\$((\$(cat ~/starts-mark)+1)) ~/claude-starts.log | grep -c -e --resume") == 4 && $(vm "tail -n +\$((\$(cat ~/starts-mark)+1)) ~/claude-starts.log | grep -e --resume | grep -c -e --remote-control || true") == 0 && $(vm "ps -axo args | grep -E \"fake-agent.sh --resume|up/codex\" | grep -v grep | wc -l | tr -d \" \"") == 5 ]]'
        check "[$mode] the finished agent is not started" '! vm "grep -q \"^finished-claude.*term= live\" ~/resumed/sessions.txt"'
    else
        vm 'ps -axo pid,args | grep -E "fake-agent|up/codex" | grep -v grep' >"$out/installer-agents.txt" || true
        echo "     info: agents after the installer update: $(vm 'grep -c "term= live" ~/after/sessions.txt') live, $(vm 'grep -c "cause= update" ~/after/sessions.txt') interrupted by update"
        check "[$mode] no conversation runs twice" '[[ -z "$(vm "ps -axo args | grep -E \"fake-agent.sh\" | grep -v grep | grep -o -E \"(--session-id|--resume) [0-9a-f-]+\" | awk \"{print \\\$2}\" | sort | uniq -d")" ]]'
    fi
}
new_agents() {
    vm 'yard new --json --scratch --no-plan-first --name new-claude --agent claude >/dev/null; yard new --json --scratch --no-plan-first --name new-codex --agent codex >/dev/null'
    sleep 8
    vm 'cd ~ && bash ~/up/snap.sh ~/new'
    check "[new] a new Claude agent starts with --remote-control and says so" '[[ $(vm "grep \"^new-claude\" ~/new/sessions.txt | grep -c \"rc= True\"") == 1 && $(vm "tail -n +\$((\$(cat ~/starts-mark)+1)) ~/claude-starts.log | grep -e --session-id | grep -c -e --remote-control | tr -d \" \"") == 1 ]]'
    check "[new] a new Codex agent has it off" 'vm "grep -q \"^new-codex .* rc= False\" ~/new/sessions.txt"'
}

# === scenario 1: the package over the old one ==========================================================
note "scenario installer: $oldv -> $newv with Installer"
reset_machine
seed_old installer
vm 'wc -l < ~/claude-starts.log > ~/starts-mark'
before_core="$(vm 'pgrep -x switchyard-core')"
vm 'date +%T; sudo installer -pkg ~/pkgs/new.pkg -target / 2>&1 | tail -2; date +%T'
wait_core "$newv" || { echo "Core $newv did not answer"; exit 1; }
sleep 12
vm 'cd ~ && bash ~/up/snap.sh ~/after'
check "[installer] Core is a new process" '[[ "$(vm "pgrep -x switchyard-core")" != "$before_core" ]]'
after_checks installer
new_agents
note "the installed files"
A=/Applications/Switchyard.app
check "signatures valid: app (deep, strict) and the three helpers with their identifiers" \
    'vm "codesign --verify --deep --strict $A && for h in yard switchyard-core switchyard-update-helper; do codesign --verify --strict $A/Contents/Helpers/\$h && codesign -dv $A/Contents/Helpers/\$h 2>&1 | grep -q Identifier=com.rcsslabs.switchyard.\$h || exit 1; done"'
check "yard is linked to the new app" '[[ "$(vm "readlink /usr/local/bin/yard")" == "$A/Contents/Helpers/yard" ]]'
check "the package receipt is $newv" 'vm "pkgutil --pkg-info com.rcsslabs.switchyard.pkg | grep -q \"version: $newv\""'
note "back to $oldv with Installer"
vm 'sudo installer -pkg ~/pkgs/old.pkg -target / 2>&1 | tail -2'
wait_core "$oldv" || echo "     Core $oldv did not answer after going back"
sleep 12
vm 'cd ~ && bash ~/up/snap.sh ~/back'
check "[back] the old version starts again and answers as $oldv" '[[ "$(core_version)" == "$oldv" ]]'
echo "     info: after going back to $oldv, sessions: $(vm 'wc -l < ~/back/sessions.txt') (were $(vm 'wc -l < ~/new/sessions.txt')); usage records: $(vm 'grep -c input_tokens ~/back/usage.json'); approvals: $(vm 'wc -l < ~/back/approvals.txt')"
check "[back] it reads its data: the agents and settings are there" '[[ $(vm "grep -c -E \"^(finished|idle|working|approval|folder)-\" ~/back/sessions.txt") -ge 5 ]] && vm "grep -q 77 ~/back/settings.json"'
diff <(vm 'python3 ~/up/compare.py keys ~/new/settings.json') <(vm 'python3 ~/up/compare.py keys ~/back/settings.json') | sed 's/^/     lost setting: /' || true
diff <(vm 'cut -d" " -f1 ~/new/sessions.txt') <(vm 'cut -d" " -f1 ~/back/sessions.txt') | sed 's/^/     agents: /' || true

note "installer scripts"
send "$repo/packaging/macos" /Users/admin/pk
vm 'sudo installer -pkg ~/pkgs/new.pkg -target / >/dev/null'
wait_core "$newv" || true
check "pkg scripts: slow removal of the old job (stand-in launchctl)" 'vm "cd ~/pk && sudo bash test-pkg-scripts.sh" >"$out/test-pkg-scripts.log" 2>&1'
check "the same package installed 10 times over a running Core: Core answers from launchd every time" \
    'vm "bash ~/up/repeat-install.sh ~/pkgs/new.pkg 10 1" >"$out/repeat-install.log" 2>&1'

# === scenario 2: through the update helper of the old version ===========================================
note "scenario helper: $oldv -> $newv through the update helper of $oldv (test key), after runs.stop_all"
reset_machine
seed_old helper
vm 'sudo cp ~/hold/switchyard-update-helper /Applications/Switchyard.app/Contents/Helpers/switchyard-update-helper; sudo chmod 755 /Applications/Switchyard.app/Contents/Helpers/switchyard-update-helper'
vm 'wc -l < ~/claude-starts.log > ~/starts-mark; touch ~/client-hold'
vm 'python3 ~/up/rpc.py runs.stop_all "{\"reason\":\"update\"}" >/dev/null || true'
check "[helper] the helper of $oldv installs the new package" \
    'vm "cd ~/hold/release && sudo /Applications/Switchyard.app/Contents/Helpers/switchyard-update-helper update.json update.json.sig Switchyard-$newv.pkg" >"$out/helper-old.log" 2>&1'
tail -3 "$out/helper-old.log"
wait_core "$newv" || { echo "Core $newv did not answer"; exit 1; }
sleep 5
vm 'cd ~ && bash ~/up/snap.sh ~/after'
# the stand-in app opens no terminals until told, so that the interruption can be read first
vm 'rm -f ~/client-hold; python3 ~/up/ctl.py "*" go'
for _ in $(seq 1 30); do [[ $(vm 'ps -axo args | grep -E "fake-agent.sh --resume|up/codex" | grep -v grep | wc -l | tr -d " "') == 5 ]] && break; sleep 3; done
sleep 5
vm 'cd ~ && bash ~/up/snap.sh ~/resumed'
after_checks helper
new_agents

# === the update from the new version to an even newer one =============================================
if [[ -n $src ]]; then
    note "packaging/release/test-update.sh with the real app"
    reset_machine
    send "$src" /Users/admin/src
    if ci_waits; then echo "a job waits for a machine: stopping"; exit 1; fi
    check "update from the new version to an even newer one (test-update.sh)" \
        'vm "cd ~/src && chmod +x packaging/release/*.sh packaging/macos/*.sh && GITHUB_ACTIONS=true PATH=\$HOME/.cargo/bin:/opt/homebrew/bin:\$PATH bash packaging/release/test-update.sh" >"$out/test-update.log" 2>&1'
    tail -4 "$out/test-update.log"
fi

# --- removal -----------------------------------------------------------------------------------------
note "removal"
vm 'cp /Applications/Switchyard.app/Contents/Resources/uninstall.sh ~/uninstall.sh'
vm 'pgrep -x Switchyard | tr "\n" " "; echo; ps -axo pid,args | grep -E "yard run|fake-|up/codex|switchyard-core" | grep -v grep | cut -c1-110' >"$out/before-removal.txt" || true
check "uninstall.sh --dry-run changes nothing" 'vm "bash ~/uninstall.sh --dry-run >/dev/null; test -d /Applications/Switchyard.app"'
vm 'bash ~/uninstall.sh' >"$out/uninstall.log" 2>&1 || true
cat "$out/uninstall.log"
vm '
echo "app: $(ls -d /Applications/Switchyard.app 2>&1)"
echo "plist: $(ls /Library/LaunchAgents/com.rcsslabs.switchyard.core.plist 2>&1)"
echo "yard link: $(ls -l /usr/local/bin/yard 2>&1)"
echo "launchd: $(launchctl print gui/$(id -u)/com.rcsslabs.switchyard.core 2>&1 | head -1)"
echo "receipt: $(pkgutil --pkg-info com.rcsslabs.switchyard.pkg 2>&1 | head -1)"
echo "processes:"; ps -axo pid,args | grep -E "Switchyard|yard run|fake-|up/codex|switchyard-core" | grep -v grep | cut -c1-110
echo "kept:"; ls -d ~/Library/Application\ Support/Switchyard ~/Library/Logs/Switchyard ~/sy-scratch ~/switchyard 2>&1
ls ~/Library/Application\ Support/Switchyard 2>&1
ls ~/Library/Preferences ~/Library/Caches ~/Library/Saved\ Application\ State 2>/dev/null | grep -i -E "switchyard|rcss"
' >"$out/after-removal.txt" 2>&1 || true
cat "$out/after-removal.txt"
check "removal: app, login service, yard link and receipt are gone" \
    '! grep -q "^app: /Applications" "$out/after-removal.txt" && grep -q "^plist: ls: .*No such file" "$out/after-removal.txt" && grep -q "^yard link: ls: .*No such file" "$out/after-removal.txt" && grep -q "^receipt: .*No receipt" "$out/after-removal.txt"'
check "removal: the owner's data is kept" 'vm "test -f ~/Library/Application\ Support/Switchyard/switchyard.db"'
exit $fail
