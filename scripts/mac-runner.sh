#!/usr/bin/env bash
#
# Runs Switchyard's Mac CI jobs on a Mac you own, each in its own virtual machine that is deleted
# after the job, so that no job of ours needs one of GitHub's Macs, which are often not available
# for 15 minutes or more.

set -euo pipefail

readonly REPO=rcss-labs/switchyard
readonly LABEL=switchyard-mac
# macOS 26 with the command line tools, Homebrew and the GitHub runner, as of 2026-12-05.
readonly BASE=ghcr.io/cirruslabs/macos-tahoe-base@sha256:f747a1980f560701c3f91ea5559371df4d12d2ff78a4b0bf34ba2d48135bb51a
readonly IMAGE=switchyard-ci
readonly RUST=1.94.1
readonly HOME_DIR="$HOME/.switchyard-ci"
# The terminal library of the Mac app, one folder for each version of its script and patches.
readonly LIBRARY_DIR="$HOME_DIR/library"
readonly SERVICE=com.rcsslabs.switchyard.ci-runner
readonly PLIST="$HOME/Library/LaunchAgents/$SERVICE.plist"
readonly JOB_MINUTES=45

cpus="${MAC_RUNNER_CPUS:-6}"
memory_mb="${MAC_RUNNER_MEMORY_MB:-8192}"
vms="${MAC_RUNNER_VMS:-1}"

# shellcheck disable=SC2016 # for the shell inside the virtual machine
GUARD_CHECK='test -x /usr/local/bin/switchyard-job-guard.sh &&
    grep -qx "ACTIONS_RUNNER_HOOK_JOB_STARTED=/usr/local/bin/switchyard-job-guard.sh" ~/actions-runner/.env'

usage() {
    cat <<'USAGE'
Usage: mac-runner.sh COMMAND

  image      Build the virtual machine image the jobs start from (27 GB download the first time)
  run        Wait for jobs and run them, until stopped with Ctrl+C
  install    Keep "run" going in the background, also after a restart
  uninstall  Stop it and send the jobs back to GitHub's Macs
  status     Show whether it runs, and what is waiting
  library [COMMIT]
             Build the terminal library of the Mac app with this Mac's Xcode, for the jobs
             (about 16 minutes). Without COMMIT it is the newest commit of main; a COMMIT is
             the full id of a commit you have looked at. Do this after every change of
             apps/macos/scripts/build-ghostty.sh or its patches reaches main, before the jobs
             that need it: they fail at once, naming this command, while it is missing.

Needs tart (brew install openai/tools/tart), jq, and gh signed in as an admin of the repository, and
softnet, which keeps a job away from this Mac and its network. After every update of softnet:
  sudo chown root "$(readlink -f "$(command -v softnet)")"
  sudo chmod u+s "$(readlink -f "$(command -v softnet)")"

Only jobs of branches in the repository itself are taken, never those of a fork. The virtual machine
gets no credentials except a registration that is good for one job.

The image has only the command line tools, and the terminal library needs Xcode. So the library is
built here, by "library", never by a job: from a clean checkout of main, and kept in
~/.switchyard-ci/library. Every virtual machine gets that folder read-only; the job that has to
fill GitHub's cache only copies from it, so nothing a job runs can decide what the library is.

While it runs, the repository variable MAC_RUNNER tells the workflows to use it, and then no job of
ours runs on a Mac of GitHub. Without the variable, and always for pull requests of forks, they use
GitHub's Macs. If this Mac is lost or stays off, delete the variable, or jobs wait for it:
  gh variable delete MAC_RUNNER

Environment:
  MAC_RUNNER_CPUS       Processors for a virtual machine (default: 6)
  MAC_RUNNER_MEMORY_MB  Memory for a virtual machine (default: 8192)
  MAC_RUNNER_VMS        Jobs at the same time, 1 or 2 (default: 1; macOS allows two at most)
  MAC_RUNNER_OPEN_NETWORK  Set to 1 to run without softnet

Exit codes: 0 success, 1 failure, 2 usage error, 3 something needed is missing
USAGE
}

log() { printf '%s %s\n' "$(date '+%F %T')" "$*"; }
die() { printf 'mac-runner.sh: %s\n' "$2" >&2; exit "$1"; }

need() {
    local tool
    for tool in tart gh jq; do
        command -v "$tool" >/dev/null || die 3 "$tool is not installed"
    done
    [[ $(uname -m) == arm64 ]] || die 3 "this needs a Mac with Apple silicon"
}

vm_exists() { tart list --source local --quiet | grep -qx "$1"; }

# Without softnet a job could reach the Mac itself and the local network. It needs root to work.
network_options() {
    local softnet
    softnet="$(command -v softnet || true)"
    if [[ -n $softnet ]]; then softnet="$(readlink -f "$softnet")"; fi
    if [[ -n $softnet && -u $softnet && $(stat -f %u "$softnet") == 0 ]]; then echo --net-softnet; fi
}

wait_for_vm() {
    local vm=$1 _
    for _ in $(seq 1 90); do
        if tart exec "$vm" true >/dev/null 2>&1; then return 0; fi
        sleep 2
    done
    log "$vm did not start"
    return 1
}

build_image() {
    local new="$IMAGE-new" pid
    mkdir -p "$HOME_DIR"
    if vm_exists "$new"; then tart delete "$new"; fi
    tart clone "$BASE" "$new"
    tart set "$new" --cpu "$cpus" --memory "$memory_mb"
    tart run --no-graphics --no-audio --no-clipboard "$new" &
    pid=$!
    # shellcheck disable=SC2064 # the values of now
    trap "kill $pid 2>/dev/null || true" EXIT
    wait_for_vm "$new"
    # Not through standard input: a program in the script that reads it would swallow the rest.
    local setup
    setup="$(cat <<'GUEST'
set -euo pipefail
eval "$(/opt/homebrew/bin/brew shellenv)"
repo=$1 rust=$2
brew install --quiet openssl@3 jq
sudo mkdir -p /usr/local/bin
# Tells packaging/release/test-update.sh that it may install packages here.
sudo touch /etc/switchyard-throwaway-vm

# The newest runner, because an older one first updates itself in every new virtual machine.
release="$(curl -fsS https://api.github.com/repos/actions/runner/releases/latest)"
asset="$(jq -c '[.assets[] | select(.name | test("^actions-runner-osx-arm64-[0-9.]+\\.tar\\.gz$"))][0]' <<<"$release")"
curl -fsSL -o /tmp/runner.tar.gz "$(jq -r .browser_download_url <<<"$asset")"
echo "$(jq -r '.digest | sub("^sha256:"; "")' <<<"$asset")  /tmp/runner.tar.gz" | shasum -a 256 --check --status
rm -rf ~/actions-runner
mkdir ~/actions-runner
tar -xzf /tmp/runner.tar.gz -C ~/actions-runner
rm /tmp/runner.tar.gz

curl -fsS --proto '=https' https://sh.rustup.rs | sh -s -- -y --quiet --profile minimal \
    --default-toolchain "$rust" --component rustfmt --component clippy

# Refuses a job before its first step runs, should GitHub ever hand over one of a fork.
sudo tee /usr/local/bin/switchyard-job-guard.sh >/dev/null <<GUARD
#!/bin/bash
set -euo pipefail
# A pull request always has to name our repository: that of a deleted fork names none.
from="\$(/opt/homebrew/bin/jq -r 'if has("pull_request") then .pull_request.head.repo.full_name else .repository.full_name end' "\$GITHUB_EVENT_PATH")"
if [[ \$GITHUB_REPOSITORY != "$repo" || \$from != "$repo" ]]; then
    echo "This machine only runs jobs of branches in $repo, not of \$from."
    exit 1
fi
GUARD
sudo chmod 0755 /usr/local/bin/switchyard-job-guard.sh
cat >~/actions-runner/.env <<ENV
LANG=en_US.UTF-8
ACTIONS_RUNNER_HOOK_JOB_STARTED=/usr/local/bin/switchyard-job-guard.sh
ENV

# The image is good only when all of this works.
"$HOME/.cargo/bin/cargo" clippy --version
~/actions-runner/bin/Runner.Listener --version
grep -qx 'ACTIONS_RUNNER_HOOK_JOB_STARTED=/usr/local/bin/switchyard-job-guard.sh' ~/actions-runner/.env
try_guard() { GITHUB_REPOSITORY="$repo" GITHUB_EVENT_PATH=<(echo "$1") /usr/local/bin/switchyard-job-guard.sh; }
ours="{\"repository\":{\"full_name\":\"$repo\"}"
try_guard "$ours}"
try_guard "$ours,\"pull_request\":{\"head\":{\"repo\":{\"full_name\":\"$repo\"}}}}"
if try_guard "$ours,\"pull_request\":{\"head\":{\"repo\":{\"full_name\":\"someone/fork\"}}}}"; then exit 1; fi
if try_guard "$ours,\"pull_request\":{\"head\":{\"repo\":null}}}"; then exit 1; fi
swift --version
sync
echo "setup finished"
GUEST
)"
    tart exec "$new" /bin/bash -c "$setup" setup "$REPO" "$RUST" | tee "$HOME_DIR/image.log"
    grep -qx 'setup finished' "$HOME_DIR/image.log" || die 1 "setting up the image did not finish"
    tart stop "$new"
    wait "$pid" || true
    trap - EXIT
    if vm_exists "$IMAGE"; then tart delete "$IMAGE"; fi
    tart rename "$new" "$IMAGE"
    log "image $IMAGE is ready"
}

# Builds the terminal library from a clean checkout and keeps it under the hash of what it was made
# from (build-ghostty.sh writes the hash itself). Jobs never write here: they get the folder read-only.
build_library() {
    local commit=${1:-} work built
    command -v git >/dev/null || die 3 "git is not installed"
    if [[ -z $commit ]]; then
        commit="$(git ls-remote "https://github.com/$REPO.git" refs/heads/main | cut -f 1)"
    fi
    [[ $commit =~ ^[0-9a-f]{40}$ ]] || die 2 "COMMIT must be the full id of a commit (40 characters)"
    xcodebuild -version >/dev/null 2>&1 || die 3 "Xcode is not ready on this Mac (open it once, or xcode-select -s)"
    work="$(mktemp -d)"
    # shellcheck disable=SC2064 # the value of now
    trap "rm -rf '$work'" EXIT
    log "building the terminal library of $commit"
    git init --quiet "$work/source"
    git -C "$work/source" fetch --quiet --depth 1 "https://github.com/$REPO.git" "$commit"
    git -C "$work/source" checkout --quiet --detach FETCH_HEAD
    [[ $(git -C "$work/source" rev-parse HEAD) == "$commit" ]] || die 1 "got another commit than $commit"
    "$work/source/apps/macos/scripts/build-ghostty.sh" --work "$work/build" "$work/out"
    built="$(cat "$work/out/built-from")"
    [[ $built =~ ^[0-9a-f]{64}$ ]] || die 1 "the library has no valid stamp"
    mkdir -p "$LIBRARY_DIR"
    rm -rf "${LIBRARY_DIR:?}/$built.new" "${LIBRARY_DIR:?}/$built"
    ditto "$work/out" "$LIBRARY_DIR/$built.new"
    # Only a complete library has its final name; a job may be reading the folder at any time.
    mv "$LIBRARY_DIR/$built.new" "$LIBRARY_DIR/$built"
    log "kept as $built; jobs for this version of the script and patches can run now"
}

# Prints how many jobs of our own branches wait for this runner.
waiting_jobs() {
    local state run
    for state in queued in_progress; do
        gh api "repos/$REPO/actions/runs?status=$state&per_page=30" \
            --jq ".workflow_runs[] | select(.head_repository.full_name == \"$REPO\") | .id"
    done | sort -u | while read -r run; do
        gh api "repos/$REPO/actions/runs/$run/jobs?per_page=50" \
            --jq ".jobs[] | select(.status == \"queued\" and (.labels | index(\"$LABEL\"))) | .id"
    done | wc -l | tr -d ' '
}

# Runs one job in a new virtual machine and deletes the machine, whatever happens.
run_job() (
    vm="$IMAGE-$(date +%s)-$RANDOM" runner='' pid='' work=''
    logfile="$HOME_DIR/logs/$vm.log" free="$HOME_DIR/free/$vm"
    touch "$free"
    # shellcheck disable=SC2329 # called by the trap
    finish() {
        rm -f "$free"
        if [[ -n $work ]]; then kill "$work" 2>/dev/null || true; fi
        tart stop --timeout 5 "$vm" >/dev/null 2>&1 || true
        if [[ -n $pid ]]; then wait "$pid" 2>/dev/null || true; fi
        tart delete "$vm" >/dev/null 2>&1 || true
        # GitHub removes it by itself after a job; this is for a machine that never got one.
        if [[ -n $runner ]]; then gh api -X DELETE "repos/$REPO/actions/runners/$runner" >/dev/null 2>&1 || true; fi
        log "$vm deleted"
    }
    trap finish EXIT
    trap 'exit 143' TERM INT
    tart clone "$IMAGE" "$vm"
    tart set "$vm" --cpu "$cpus" --memory "$memory_mb" --random-mac
    # The Mac must not fall asleep during a job.
    mkdir -p "$LIBRARY_DIR"
    # shellcheck disable=SC2046 # nothing or one option
    caffeinate -i tart run --no-graphics --no-audio --no-clipboard "--dir=library:$LIBRARY_DIR:ro" \
        $(network_options) "$vm" >"$logfile" 2>&1 &
    pid=$!
    wait_for_vm "$vm"
    # Without the guard a fork's job that asks for this runner by name would be run.
    if ! tart exec "$vm" /bin/bash -c "$GUARD_CHECK"; then
        log "the image has no job guard: run '$0 image' again"
        exit 1
    fi
    registration="$(gh api -X POST "repos/$REPO/actions/runners/generate-jitconfig" \
        -f name="$vm" -F runner_group_id=1 -f "labels[]=$LABEL")"
    runner="$(jq -r .runner.id <<<"$registration")"
    # shellcheck disable=SC2016 # for the shell inside
    jq -r .encoded_jit_config <<<"$registration" |
        tart exec -i "$vm" /bin/bash -c 'read -r config; cd ~/actions-runner
            export PATH="$HOME/.cargo/bin:/usr/local/bin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin:/bin:/usr/sbin:/sbin"
            exec ./run.sh --jitconfig "$config"' \
            >>"$logfile" 2>&1 &
    work=$!
    log "$vm started"
    for ((seconds = 0; seconds < JOB_MINUTES * 60; seconds += 5)); do
        if ! kill -0 "$work" 2>/dev/null; then break; fi
        if [[ -e $free ]] && grep -q 'Running job' "$logfile"; then rm -f "$free"; fi
        if ((seconds == 180)) && [[ -e $free ]]; then
            log "$vm got no job"
            exit 0
        fi
        sleep 5
    done
    grep -E 'Running job|completed with result' "$logfile" | sed "s/^/$vm: /" || true
)

count() { if [[ -z $1 ]]; then echo 0; else wc -l <<<"$1" | tr -d ' '; fi; }

run_loop() {
    vm_exists "$IMAGE" || die 3 "no image yet: run '$0 image' first"
    if [[ $vms != 1 && $vms != 2 ]]; then die 2 "MAC_RUNNER_VMS must be 1 or 2"; fi
    if [[ -z $(network_options) && ${MAC_RUNNER_OPEN_NETWORK:-} != 1 ]]; then
        die 3 "softnet is not set up, so a job could reach this Mac and its network (see --help)"
    fi
    mkdir -p "$HOME_DIR/logs" "$HOME_DIR/free"
    if ! mkdir "$HOME_DIR/lock" 2>/dev/null; then
        if kill -0 "$(cat "$HOME_DIR/lock/pid" 2>/dev/null)" 2>/dev/null; then die 1 "it already runs"; fi
    fi
    echo $$ >"$HOME_DIR/lock/pid"
    local left
    tart list --source local --quiet | { grep "^$IMAGE-[0-9]" || true; } | while read -r left; do
        tart stop --timeout 5 "$left" >/dev/null 2>&1 || true
        tart delete "$left"
    done
    rm -f "$HOME_DIR/free"/*
    find "$HOME_DIR/logs" -name '*.log' -mtime +14 -delete
    # shellcheck disable=SC2329 # called by the trap
    stop() {
        gh variable delete MAC_RUNNER --repo "$REPO" >/dev/null 2>&1 || true
        local child
        for child in $(jobs -rp); do kill "$child" 2>/dev/null || true; done
        wait
        rm -rf "$HOME_DIR/lock"
        log "stopped; jobs go to GitHub's Macs"
    }
    trap stop EXIT
    trap 'exit 0' TERM INT
    gh variable set MAC_RUNNER --repo "$REPO" --body "$LABEL"
    log "waiting for jobs ($vms at a time, $cpus processors, $memory_mb MB)"
    local waiting running free
    while true; do
        # Not "|| echo 0" inside: the count has printed a 0 by then, and two of them end the script.
        waiting="$(waiting_jobs 2>/dev/null)" || waiting=0
        # A machine that has not taken its job yet is the answer to one of the waiting jobs.
        free="$(ls "$HOME_DIR/free")"
        waiting=$((waiting - $(count "$free")))
        running="$(jobs -rp)"
        running="$(count "$running")"
        while ((waiting > 0 && running < vms)); do
            run_job &
            waiting=$((waiting - 1)) running=$((running + 1))
            sleep 1
        done
        sleep 10 &
        wait $! || true
    done
}

install_service() {
    vm_exists "$IMAGE" || die 3 "no image yet: run '$0 image' first"
    mkdir -p "$HOME_DIR/logs" "$(dirname "$PLIST")"
    install -m 0755 "${BASH_SOURCE[0]}" "$HOME_DIR/mac-runner.sh"
    cat >"$PLIST" <<XML
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>$SERVICE</string>
    <key>ProgramArguments</key>
    <array>
        <string>$(command -v bash)</string><string>$HOME_DIR/mac-runner.sh</string><string>run</string>
    </array>
    <key>EnvironmentVariables</key>
    <dict>
        <key>PATH</key><string>/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
        <key>MAC_RUNNER_CPUS</key><string>$cpus</string>
        <key>MAC_RUNNER_MEMORY_MB</key><string>$memory_mb</string>
        <key>MAC_RUNNER_VMS</key><string>$vms</string>
    </dict>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><true/>
    <key>ExitTimeOut</key><integer>60</integer>
    <key>StandardOutPath</key><string>$HOME_DIR/logs/service.txt</string>
    <key>StandardErrorPath</key><string>$HOME_DIR/logs/service.txt</string>
</dict>
</plist>
XML
    launchctl bootout "gui/$(id -u)/$SERVICE" 2>/dev/null || true
    # It ends in the background, and starting it before that fails.
    local _
    for _ in $(seq 1 60); do
        if ! launchctl print "gui/$(id -u)/$SERVICE" >/dev/null 2>&1; then break; fi
        sleep 1
    done
    launchctl bootstrap "gui/$(id -u)" "$PLIST"
    log "installed; stop it with '$0 uninstall'"
}

uninstall_service() {
    launchctl bootout "gui/$(id -u)/$SERVICE" 2>/dev/null || true
    rm -f "$PLIST"
    gh variable delete MAC_RUNNER --repo "$REPO" 2>/dev/null || true
    log "stopped; the image is still there: 'tart delete $IMAGE' removes it"
}

show_status() {
    if launchctl print "gui/$(id -u)/$SERVICE" >/dev/null 2>&1; then echo "service: installed"; else echo "service: not installed"; fi
    echo "MAC_RUNNER: $(gh variable get MAC_RUNNER --repo "$REPO" 2>/dev/null || echo 'not set, GitHub runs the jobs')"
    echo "waiting jobs: $(waiting_jobs)"
    tart list --source local | grep -E "^Source|$IMAGE" || true
    echo "terminal libraries kept: $(find "$LIBRARY_DIR" -mindepth 1 -maxdepth 1 -not -name '*.new' 2>/dev/null | wc -l | tr -d ' ')"
    tail -5 "$HOME_DIR/logs/service.txt" 2>/dev/null || true
}

case "${1:-}" in
    --help | -h) usage ;;
    image) need; build_image ;;
    run) need; run_loop ;;
    install) need; install_service ;;
    uninstall) need; uninstall_service ;;
    status) need; show_status ;;
    library) if (($# > 2)); then usage >&2; exit 2; fi; build_library "${2:-}" ;;
    *) usage >&2; exit 2 ;;
esac
