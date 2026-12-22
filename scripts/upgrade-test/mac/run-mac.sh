#!/usr/bin/env bash
#
# Update test of an installed Switchyard 0.1.1 (the released .pkg) to a newer .pkg, on a Mac, in a
# virtual machine only: tart, cloned from the CI image, started like scripts/mac-runner.sh does it
# (no window, softnet, which keeps it off this Mac and its network). It installs 0.1.1, starts Core
# and the app in the logged-in session, seeds settings, usage and agents (the stand-ins of
# scripts/fake-agent.sh, running in the bundled tmux of 0.1.1), installs the new package over it,
# lists what the owner would see, then runs packaging/release/test-update.sh (the update from the
# new version to an even newer one with the real app) and removes Switchyard.
#
# What differs from a real Mac: Gatekeeper is off in the image, claude and codex are stand-ins, the
# owner's clicks are done through System Events (the image lets sshd post them).

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: run-mac.sh --old-pkg FILE --new-pkg FILE [--src DIR] [--helper011 DIR] [--image NAME] [--name NAME] [--keep]

  --old-pkg FILE  the released 0.1.1 package (gh release download v0.1.1 -p Switchyard-0.1.1.pkg)
  --new-pkg FILE  the package built from this tree (packaging/macos/build-pkg.sh)
  --src DIR       this tree, with apps/macos/.build/debug/Switchyard built (git ls-files plus that
                  one file); without it packaging/release/test-update.sh is not run
  --helper011 DIR the update helper of v0.1.1 built with a test key (switchyard-update-helper) and
                  release/ with update.json(.sig) of the new package signed with that key; the new
                  package then goes through the real helper of 0.1.1
  --image NAME    the local tart image to clone (default: switchyard-ci)
  --name NAME     the name of the machine (default: sy-macup-1)
  --keep          leave the machine (running) when done; tart delete NAME removes it

Starts only when at most one other virtual machine runs (macOS allows two, CI needs them), and stops
the machine at once when a job waits for the Mac runner because of it. Never touches this Mac.
Output: one PASS or FAIL line per check, screenshots in ./macup-out/ (override with OUT=DIR).

Exit codes: 0 all checks passed, 1 a check failed, 2 usage error, 3 a machine is not free
USAGE
}
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
old='' new='' src='' helper011='' image=switchyard-ci name=sy-macup-1 keep=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --old-pkg) old=${2:?}; shift 2 ;;
        --new-pkg) new=${2:?}; shift 2 ;;
        --src) src=${2:?}; shift 2 ;;
        --helper011) helper011=${2:?}; shift 2 ;;
        --image) image=${2:?}; shift 2 ;;
        --name) name=${2:?}; shift 2 ;;
        --keep) keep=true; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ -f $old && -f $new ]] || { usage >&2; exit 2; }
out="${OUT:-$PWD/macup-out}"
mkdir -p "$out"
tmp="$(mktemp -d)"
fail=0
check() { if eval "$2"; then echo "PASS $1"; else echo "FAIL $1"; fail=1; fi; }
note() { echo "---- $*"; }

# At most two virtual Macs run at once, and CI needs them.
running_others() { tart list --source local | awk -v me="$name" '$NF == "running" && $2 != me' | wc -l | tr -d ' '; }
if (($(running_others) > 1)); then echo "run-mac.sh: two other machines run; CI needs them" >&2; exit 3; fi

vm() { tart exec "$name" bash -c "$1"; }
# Over ssh the commands are children of sshd, which the image allows to click and to take pictures.
vmgui() { ssh -i "$tmp/key" -o IdentitiesOnly=yes -o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=no -o LogLevel=ERROR "admin@$(tart ip "$name")" "$1"; }
send() { tar cf - -C "$1" . | tart exec -i "$name" bash -c "mkdir -p '$2' && tar xf - -C '$2'"; }
shot() { vmgui "screencapture -x /tmp/shot.png; cat /tmp/shot.png" >"$out/$1.png"; }
texts() { vmgui "osascript ~/up/ui-texts.scpt 2>&1"; }
core_version() { vm 'python3 ~/up/rpc.py system.ping 2>/dev/null | python3 -c "import json,sys; print(json.load(sys.stdin)[\"version\"])"' 2>/dev/null || true; }
wait_core() { for _ in $(seq 1 60); do [[ "$(core_version)" == "$1" ]] && return 0; sleep 2; done; return 1; }
# A job that waits for our runner because of this machine: stop at once.
ci_waits() { [[ $(gh api 'repos/rcss-labs/switchyard/actions/runs?status=queued' --jq '.total_count' 2>/dev/null || echo 0) -gt 0 ]]; }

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

# --- what is installed and where -------------------------------------------------------------------
send "$here/guest" /Users/admin/up
# The stand-in of 0.1.1 has no "work" line (it came later): the same line as in the stand-in of today.
git -C "$here" show v0.1.1:scripts/fake-agent.sh | python3 "$here/guest/patch-old-fake.py" |
    tart exec -i "$name" bash -c 'cat > ~/up/fake-old.sh'
tart exec -i "$name" bash -c 'cat > ~/up/fake-new.sh' <"$here/../../fake-agent.sh"
tart exec -i "$name" bash -c 'cat > ~/pkgs/old.pkg' <"$old"
tart exec -i "$name" bash -c 'cat > ~/pkgs/new.pkg' <"$new"
vm 'chmod +x ~/up/*; echo old > ~/up/mode'

note "install 0.1.1, start the app, seed"
vm 'sudo installer -pkg ~/pkgs/old.pkg -target / >/dev/null'
wait_core 0.1.1 || { echo "Core 0.1.1 did not start"; exit 1; }
vm 'mkdir -p ~/up/owner-bin; cp /Applications/Switchyard.app/Contents/Helpers/tmux ~/up/owner-bin/tmux'
# The first picture of the screen makes macOS ask twice whether it is allowed: answer, as the owner would.
vmgui 'screencapture -x /tmp/warmup.png' || true
for _ in 1 2 3; do
    vmgui 'osascript -e "tell application \"System Events\" to tell process \"UserNotificationCenter\" to click button \"Allow\" of window 1"' >/dev/null 2>&1 || true
    sleep 1
done
vmgui 'open --env SWITCHYARD_NO_NOTIFICATIONS=1 /Applications/Switchyard.app'
for _ in $(seq 1 30); do [[ -n "$(vm 'pgrep -x Switchyard' || true)" ]] && break; sleep 1; done
old_app="$(vm 'pgrep -x Switchyard')"
vm 'cd ~ && bash ~/up/seed-old.sh' | tail -2
sleep 5
vm 'cd ~ && bash ~/up/snap.sh ~/before'
before_core="$(vm 'pgrep -x switchyard-core')"
owner_tmux_pid="$(vm 'pgrep -f "owner-bin/tmux new-session"')"
old_agent_pids="$(vm 'pgrep -f "fake-old.sh|up/codex" | tr "\n" " "')"
shot before-old-app
check "before: Core 0.1.1, four agents in the bundled tmux of Switchyard, one finished, owner's tmux there" \
    '[[ $(vm "grep -c \"tmux= sy-\" ~/before/sessions.txt") == 5 && $(vm "grep -c \"^finished-claude done\" ~/before/sessions.txt") == 1 && $(wc -w <<<"$old_agent_pids") == 4 && -n $owner_tmux_pid ]]'

# --- the update --------------------------------------------------------------------------------------
note "install the new package over it"
vm 'echo new > ~/up/mode'
vm 'date +%T; sudo installer -pkg ~/pkgs/new.pkg -target / 2>&1 | tail -2; date +%T'
wait_core 0.1.2 || { echo "Core 0.1.2 did not answer"; exit 1; }
sleep 10
vm 'cd ~ && bash ~/up/snap.sh ~/after1'
core_now="$(vm 'pgrep -x switchyard-core')"
launchd_state="$(vm 'launchctl print gui/$(id -u)/com.rcsslabs.switchyard.core')"
check "Core is the new version" '[[ "$(core_version)" == 0.1.2 ]]'
check "Core runs from launchd as a new process, without the old abandon-process-group setting" \
    '[[ $launchd_state == *"state = running"* && $core_now != "$before_core" && -n $core_now && $launchd_state != *"abandon process group"* ]]'
check "settings kept" 'vm "diff <(grep -v suggest_workspace ~/after1/settings.json | sed \"s/,\\\$//\") <(sed \"s/,\\\$//\" ~/before/settings.json)" >/dev/null'
check "usage history kept (both records)" '[[ "$(vm "grep -c input_tokens ~/before/usage.json")" == "$(vm "grep -c input_tokens ~/after1/usage.json")" && "$(vm "grep -c input_tokens ~/after1/usage.json")" -ge 2 ]]'
names_before="$(vm 'cut -d" " -f1 ~/before/sessions.txt | tr "\n" " "')"
names_after="$(vm 'cut -d" " -f1 ~/after1/sessions.txt | tr "\n" " "')"
check "agent history kept: the same five sessions, the finished one still finished" \
    '[[ $names_before == "$names_after" ]] && vm "grep -q \"^finished-claude done\" ~/after1/sessions.txt"'
check "no tmux server of Switchyard is left" '[[ -z "$(vm "pgrep -f \"tmux -S .*Application Support/Switchyard\"" || true)" ]]'
left="$(vm "for p in $old_agent_pids; do kill -0 \$p 2>/dev/null && echo \$p; done" || true)"
check "the old agents are gone (every old pid)" '[[ -z $left ]]'
check "the owner's own tmux is untouched (same process, session alive)" \
    '[[ "$(vm "pgrep -f \"owner-bin/tmux new-session\"")" == "$owner_tmux_pid" ]] && vm "~/up/owner-bin/tmux has-session -t owner-own"'
check "the four old agents are interrupted with cause update" '[[ $(vm "grep -c \"cause= update\" ~/after1/sessions.txt") == 4 ]]'
check "the working and the waiting agent were working, the idle ones not" \
    '[[ $(vm "grep -E \"^(approval|working)-claude .*was_working= True\" ~/after1/sessions.txt | wc -l") -eq 2 && $(vm "grep -E \"^idle-.* was_working= False\" ~/after1/sessions.txt | wc -l") -eq 2 ]]'
check "nothing is started before an app asks (no conversation twice)" '[[ -z "$(vm "pgrep -f \"fake-new.sh|up/codex|fake-old.sh\"" || true)" ]]'
check "the old app is still the old process" '[[ "$(vm "pgrep -x Switchyard")" == "$old_app" ]]'
# The banner of a notification of macOS covers the button: hover, close it.
vmgui 'swift -e "import CoreGraphics; CGWarpMouseCursorPosition(CGPoint(x: 800, y: 90))"' || true
vmgui 'osascript -e "tell application \"System Events\" to click at {668, 52}"' >/dev/null 2>&1 || true
sleep 2
shot after-core-old-app
texts >"$out/texts-old-app.txt" || true
check "the old app says that Switchyard was updated" '[[ "$(texts)" == *"Switchyard was updated to 0.1.2"* ]]'

note "restart the old app (its button)"
vmgui 'osascript -e "tell application \"System Events\" to click at {946, 100}"' >/dev/null 2>&1 || true
gone=false new_app=''
for _ in $(seq 1 30); do
    now="$(vm 'pgrep -x Switchyard | tr "\n" " "')"
    if [[ -n $now && $now != *"$old_app"* ]]; then gone=true new_app="${now% }"; break; fi
    sleep 1
done
check "the old app process is gone and one new app runs" '$gone && [[ $new_app =~ ^[0-9]+$ && $new_app != "$old_app" ]]'
sleep 30
vm 'cd ~ && bash ~/up/snap.sh ~/after2'
shot after-restart-new-app
resumes="$(vm 'ps -axo args | grep "fake-new.sh --resume" | grep -v grep | sed "s/.*--resume \([^ ]*\).*/\1/" | sort' || true)"
codex_runs="$(vm 'ps -axo args | grep "up/codex" | grep -v grep | wc -l | tr -d " "')"
check "each conversation runs once, as a resume (claude x3, codex x1)" '[[ $(wc -l <<<"$resumes") -eq 3 && -z "$(uniq -d <<<"$resumes")" && $codex_runs == 1 ]]'
check "no old stand-in runs" '[[ -z "$(vm "pgrep -f fake-old.sh" || true)" ]]'
check "the finished agent is not started" '! vm "grep -q \"^finished-claude.*term= live\" ~/after2/sessions.txt"'
check "after the resume: the idle claude asks a question, codex (no hooks) asks in the terminal, the two that were cut off are interrupted" \
    '[[ $(vm "grep -c \"waiting_on_me question\" ~/after2/sessions.txt") -eq 1 && $(vm "grep -c \"waiting_on_me terminal\" ~/after2/sessions.txt") -eq 1 && $(vm "grep -c \"waiting_on_me interrupted\" ~/after2/sessions.txt") -eq 2 ]]'
t="$(texts)"
printf '%s\n' "$t" >"$out/texts-new-app.txt"
check "the new app shows the agents" '[[ $t == *idle-claude* && $t == *working-claude* && $t == *approval-claude* && $t == *idle-codex* && $t == *finished-claude* ]]'
# A restart of Core alone touches no agent (they are children of yard run in the app's terminals).
agents_before="$(vm 'pgrep -f "fake-new.sh|up/codex" | sort | tr "\n" " "')"
vm 'launchctl kickstart -k gui/$(id -u)/com.rcsslabs.switchyard.core'
wait_core 0.1.2 || true
sleep 15
check "a restart of Core alone leaves the agents running, none twice" \
    '[[ "$(vm "pgrep -f \"fake-new.sh|up/codex\" | sort | tr \"\\n\" \" \"")" == "$agents_before" ]]'

note "the installed files"
A=/Applications/Switchyard.app
check "bundled tmux is gone from the app and from the package" '[[ -z "$(vm "find $A -iname \"*tmux*\"; pkgutil --files com.rcsslabs.switchyard.pkg | grep -i tmux" || true)" ]]'
check "signatures valid: app (deep, strict) and the three helpers with their identifiers" \
    'vm "codesign --verify --deep --strict $A && for h in yard switchyard-core switchyard-update-helper; do codesign --verify --strict $A/Contents/Helpers/\$h && codesign -dv $A/Contents/Helpers/\$h 2>&1 | grep -q Identifier=com.rcsslabs.switchyard.\$h || exit 1; done"'
check "yard is linked to the new app" '[[ "$(vm "readlink /usr/local/bin/yard")" == "$A/Contents/Helpers/yard" ]]'
check "the launchd plist no longer keeps Core's children alive" '[[ -z "$(vm "plutil -p /Library/LaunchAgents/com.rcsslabs.switchyard.core.plist | grep AbandonProcessGroup" || true)" ]]'
check "the package receipt is 0.1.2" 'vm "pkgutil --pkg-info com.rcsslabs.switchyard.pkg | grep -q \"version: 0.1.2\""'

# --- the installer scripts against a slow launchd, and the same package ten times ------------------
note "installer scripts"
send "$here/../../../packaging/macos" /Users/admin/pk
check "pkg scripts: slow removal of the old job (stand-in launchctl)" 'vm "cd ~/pk && sudo bash test-pkg-scripts.sh" >"$out/test-pkg-scripts.log" 2>&1'
check "the same package installed 10 times over a running Core: Core answers from launchd every time" \
    'vm "bash ~/up/repeat-install.sh ~/pkgs/new.pkg 10 1" >"$out/repeat-install.log" 2>&1'

# --- 0.1.1 to the new version through the helper of 0.1.1, with agents -------------------------------
reset_machine() {
    vm 'launchctl bootout gui/$(id -u)/com.rcsslabs.switchyard.core 2>/dev/null; pkill -x Switchyard; pkill -f "yard run"; pkill -f fake-; pkill -f up/codex; ~/up/owner-bin/tmux kill-server 2>/dev/null; sleep 3
        d="$HOME/Library/Application Support"; if [ -e "$d/Switchyard" ]; then /bin/mv "$d/Switchyard" "$d/Switchyard.kept-$(date +%s)"; fi; /bin/rm -rf ~/.claude/projects ~/sy-scratch; true'
}
if [[ -n $helper011 ]]; then
    note "0.1.1 -> new through the update helper of 0.1.1"
    reset_machine
    send "$helper011" /Users/admin/h011
    vm 'echo old > ~/up/mode; sudo installer -pkg ~/pkgs/old.pkg -target / >/dev/null'
    wait_core 0.1.1 || { echo "Core 0.1.1 did not start"; exit 1; }
    vm 'sudo cp ~/h011/switchyard-update-helper /Applications/Switchyard.app/Contents/Helpers/switchyard-update-helper; sudo chmod 755 /Applications/Switchyard.app/Contents/Helpers/switchyard-update-helper'
    vm 'cd ~ && bash ~/up/seed-old.sh' | tail -1
    vm 'echo new > ~/up/mode'
    check "the helper of 0.1.1 installs the new package" \
        'vm "cd ~/h011/release && sudo /Applications/Switchyard.app/Contents/Helpers/switchyard-update-helper update.json update.json.sig Switchyard-0.1.2.pkg" >"$out/helper011.log" 2>&1'
    tail -3 "$out/helper011.log"
    check "Core is 0.1.2 and runs from launchd after it" 'wait_core 0.1.2 && vm "launchctl print gui/\$(id -u)/com.rcsslabs.switchyard.core | grep -q \"state = running\""'
    sleep 10
    vm 'cd ~ && bash ~/up/snap.sh ~/after-helper011'
    check "the old agents were ended and are interrupted with cause update (helper of 0.1.1)" '[[ $(vm "grep -c \"cause= update\" ~/after-helper011/sessions.txt") == 4 && -z "$(vm "pgrep -f \"fake-old.sh|tmux -S .*Application Support/Switchyard\"" || true)" ]]'
fi

# --- the update from the new version to an even newer one -------------------------------------------
if [[ -n $src ]]; then
    note "packaging/release/test-update.sh with the real app"
    # It wants exactly one app of its own to run, and starts it itself; with agents running the app
    # asks the owner first, so it starts from an empty machine as in CI.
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
