#!/usr/bin/env bash
#
# Updates a really installed Switchyard to a newer version, on a throwaway CI machine.
# Uses its own signing key and a local release server; nothing is published.

set -euo pipefail

if [[ ${1:-} == --help || $# -ne 0 ]]; then
    echo "Usage: test-update.sh   (GitHub Actions only: installs Switchyard as root)"
    echo "Exit codes: 0 updated, 1 failure, 2 usage error"
    [[ ${1:-} == --help ]] && exit 0
    exit 2
fi
# The virtual machine of scripts/mac-runner.sh, which is deleted after the job. The mark alone is not
# enough: a real Mac never says that it runs in a virtual machine.
own_vm() { [[ -e /etc/switchyard-throwaway-vm && $(sysctl -n kern.hv_vmm_present 2>/dev/null) == 1 ]]; }
if [[ ${GITHUB_ACTIONS:-} != true ]] || { [[ ${RUNNER_ENVIRONMENT:-} != github-hosted ]] && ! own_vm; }; then
    echo "test-update.sh: installs system packages, so it runs only on a machine that is thrown away" >&2
    exit 1
fi

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"
mac=false
[[ $(uname -s) == Darwin ]] && mac=true
if $mac; then
    PATH="$(brew --prefix openssl@3)/bin:$PATH"
    export PATH
fi
work="$(mktemp -d)"
old="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
new="${old%.*}.$((${old##*.} + 1))"
site="$work/site"
mkdir -p "$site/latest/download" "$site/download/v$new" "$work/old"

openssl genpkey -algorithm ed25519 -out "$work/key.pem"
SWITCHYARD_UPDATE_PUBLIC_KEY="$(openssl pkey -in "$work/key.pem" -pubout -outform DER | tail -c 32 | base64)"
export SWITCHYARD_UPDATE_PUBLIC_KEY SWITCHYARD_UPDATE_URL=http://127.0.0.1:8765

# Core, yard and the helper take part in an update, and on a Mac the app, which replaces itself;
# other checks build and install the complete packages. The Linux app and the remote Runner are
# stand-ins, and the programs are built without optimisation, which takes a fraction of the time.
mac_app=apps/macos/.build/debug/Switchyard
if $mac && [[ ! -x $mac_app ]]; then
    echo "test-update.sh: $mac_app is missing: run apps/macos/scripts/test.sh first" >&2
    exit 1
fi
mkdir -p "$work/runner"
for arch in amd64 arm64; do cp /bin/ls "$work/runner/switchyard-runner-linux-$arch"; done
export SWITCHYARD_RUNNER_SOURCE="$work/runner"
export CARGO_PROFILE_DEV_DEBUG=0
build() {
    cargo build --locked -p switchyard-core -p yard -p switchyard-update
    if $mac; then
        local app="$work/Switchyard.app"
        mkdir -p "$app/Contents/MacOS"
        cp "$mac_app" "$app/Contents/MacOS/Switchyard"
        sed -e "s/@VERSION@/$1/g" -e 's/@BUNDLE_ID@/com.rcsslabs.switchyard/g' -e 's/@MIN_OS@/15.0/g' \
            apps/macos/Resources/Info.plist.in >"$app/Contents/Info.plist"
        SWITCHYARD_APP="$app" SWITCHYARD_BIN_SOURCE="$repo_root/target/debug" \
            packaging/macos/build-pkg.sh --version "$1" --output "$2"
    else
        cargo build --locked -p switchyard-launcher
        install -D -m 0755 target/debug/yard "$work/app/usr/bin/switchyard"
        packaging/linux/build-deb.sh --desktop gnome --bin-dir target/debug --runner-dir "$work/runner" \
            --app-root "$work/app" --out-dir "$2" --version "$1"
    fi
}
set_version() {
    perl -pi -e "s/^version = \"\\Q$old\\E\"/version = \"$new\"/" Cargo.toml apps/gnome/Cargo.toml
    # The project's own crates are the ones in the lock files without a source.
    perl -0pi -e "s/(name = \"[a-z-]+\"\\nversion = \")\\Q$old\\E(\"\\n(?!source))/\${1}$new\$2/g" \
        Cargo.lock apps/gnome/Cargo.lock
    packaging/release/check-version.sh "$new"
}

build "$old" "$work/old"
set_version
release="$site/download/v$new"
build "$new" "$release"
# The list names every package of a release; only this system's is real here.
for name in "Switchyard-$new.pkg" switchyard-{gnome,kde}_"$new"_{amd64,arm64}.deb; do
    [[ -f $release/$name ]] || echo placeholder >"$release/$name"
done
mac_arch=arm64
if $mac && [[ $(uname -m) == x86_64 ]]; then mac_arch=amd64; fi
packaging/release/make-manifest.sh --version "$new" --dir "$release" --key "$work/key.pem" --mac-arch "$mac_arch"
cp "$release"/update.json* "$site/latest/download/"
python3 -m http.server 8765 --bind 127.0.0.1 --directory "$site" >"$work/http.log" 2>&1 &
server=$!
finish() {
    local code=$?
    kill "$server" || true
    if [[ $code -ne 0 ]]; then
        echo "requests to the local release page:"
        cat "$work/http.log"
    fi
    if [[ $code -ne 0 && $mac == false ]]; then
        systemctl --user show switchyard-core.service -p ActiveState,SubState,Result,ExecMainStatus,NRestarts || true
        journalctl --user -u switchyard-core.service --no-pager --lines 20 --output cat || true
    fi
}
trap finish EXIT
# Python first looks up the name of the address, which can take many seconds on a Mac.
curl --fail --silent --show-error --output /dev/null --retry 60 --retry-delay 1 --retry-connrefused \
    http://127.0.0.1:8765/latest/download/update.json
echo "the local release page answers after $SECONDS s"

if $mac; then
    sudo installer -pkg "$work/old/Switchyard-$old.pkg" -target /
    helpers=/Applications/Switchyard.app/Contents/Helpers
    socket="$HOME/Library/Application Support/Switchyard/core.sock" helper="$helpers/switchyard-update-helper"
    launchctl print "gui/$(id -u)/com.rcsslabs.switchyard.core" >/dev/null
    package="$release/Switchyard-$new.pkg"
    update=(sudo "$helper" "$release/update.json" "$release/update.json.sig" "$package")
else
    # Stands in for the owner typing the password; everything else is the real path.
    sudo mkdir -p /etc/polkit-1/rules.d
    echo 'polkit.addRule(function(a) { if (a.id == "com.rcsslabs.switchyard.update") return polkit.Result.YES; });' |
        sudo tee /etc/polkit-1/rules.d/10-update-test.rules >/dev/null
    sudo loginctl enable-linger "$USER"
    XDG_RUNTIME_DIR="/run/user/$(id -u)"
    export XDG_RUNTIME_DIR
    sudo apt-get update -q
    sudo apt-get install -y -q "$work/old/switchyard-gnome_${old}_$(dpkg --print-architecture).deb"
    systemctl --user daemon-reload
    systemctl --user start switchyard-core.service
    socket="$XDG_RUNTIME_DIR/switchyard.sock" helper=/usr/lib/switchyard/switchyard-update-helper
    package="$release/switchyard-gnome_${new}_$(dpkg --print-architecture).deb"
    update=()
fi

# Every process of the installed app, one per line.
app_pids() { pgrep -x -u "$(id -u)" Switchyard || true; }
if $mac; then
    # Both packages hold the app of this source, so this is also how it leaves for the next release.
    mkdir -p "$work/run"
    open -n --env SWITCHYARD_SNAPSHOT_DIR="$work/run" --env SWITCHYARD_SCENARIO=restart-after-update \
        --env SWITCHYARD_NO_NOTIFICATIONS=1 /Applications/Switchyard.app
    for _ in $(seq 1 60); do [[ -n $(app_pids) ]] && break; sleep 0.5; done
    old_app="$(app_pids)"
    if [[ ! $old_app =~ ^[0-9]+$ ]]; then
        echo "test-update.sh: expected one running app, found: ${old_app:-none}" >&2
        exit 1
    fi
fi

# A changed package must be refused before anything is installed.
cp "$package" "$work/changed"
echo x >>"$work/changed"
if sudo "$helper" "$release/update.json" "$release/update.json.sig" "$work/changed"; then
    echo "test-update.sh: the helper installed a changed package" >&2
    exit 1
fi
python3 packaging/release/test-update.py "$socket" "$old" "$new" \
    ${update[@]+"${update[@]}"}
if $mac; then
    # The app is asked to restart itself, as "Restart Switchyard" does. The old one has to go.
    touch "$work/run/restart-after-update.go"
    new_app=
    for _ in $(seq 1 120); do
        new_app="$(app_pids)"
        [[ $new_app =~ ^[0-9]+$ && $new_app != "$old_app" ]] && break
        sleep 0.5
    done
    if [[ ! $new_app =~ ^[0-9]+$ || $new_app == "$old_app" ]]; then
        echo "test-update.sh: the old app ($old_app) was not replaced; running now: ${new_app:-none}" >&2
        exit 1
    fi
    # The new one stays, and does not restart itself again.
    sleep 5
    if [[ $(app_pids) != "$new_app" ]]; then
        echo "test-update.sh: the new app ($new_app) did not stay; running now: $(app_pids)" >&2
        exit 1
    fi
    echo "the app was replaced: process $old_app is gone, $new_app runs"
fi
echo "test-update.sh: passed"
