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
if [[ ${GITHUB_ACTIONS:-} != true || ${RUNNER_ENVIRONMENT:-} != github-hosted ]]; then
    echo "test-update.sh: installs system packages, so it runs only on a GitHub-hosted machine" >&2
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

build() {
    if $mac; then
        packaging/macos/build-pkg.sh --version "$1" --output "$2"
    else
        packaging/linux/build-deb-container.sh --desktop gnome --version "$1" --output "$2"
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
packaging/release/make-manifest.sh --version "$new" --dir "$release" --key "$work/key.pem"
cp "$release"/update.json* "$site/latest/download/"
python3 -m http.server 8765 --bind 127.0.0.1 --directory "$site" >"$work/http.log" 2>&1 &
server=$!
trap 'kill "$server"' EXIT

if $mac; then
    sudo installer -pkg "$work/old/Switchyard-$old.pkg" -target /
    data="$HOME/Library/Application Support/Switchyard"
    helpers=/Applications/Switchyard.app/Contents/Helpers
    socket="$data/core.sock" tmux="$helpers/tmux" helper="$helpers/switchyard-update-helper"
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
    data="$HOME/.local/share/switchyard"
    socket="$XDG_RUNTIME_DIR/switchyard.sock" tmux=/usr/bin/tmux helper=/usr/lib/switchyard/switchyard-update-helper
    package="$release/switchyard-gnome_${new}_$(dpkg --print-architecture).deb"
    update=()
fi

# A changed package must be refused before anything is installed.
cp "$package" "$work/changed"
echo x >>"$work/changed"
if sudo "$helper" "$release/update.json" "$release/update.json.sig" "$work/changed"; then
    echo "test-update.sh: the helper installed a changed package" >&2
    exit 1
fi
python3 packaging/release/test-update.py "$socket" "$tmux" "$data/tmux/server.sock" "$old" "$new" \
    ${update[@]+"${update[@]}"}
echo "test-update.sh: passed"
