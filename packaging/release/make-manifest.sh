#!/usr/bin/env bash
#
# Writes update.json, the list of packages that installed copies of Switchyard read, and signs it.

set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: make-manifest.sh --version X.Y.Z --dir DIR --key FILE [--notes FILE] [--url URL]
                        [--mac-arch arm64|amd64]

DIR holds the release packages; update.json and update.json.sig are written there.
Every package that belongs to a release must be present.

  --key FILE   Ed25519 private key (PEM)
  --notes FILE Release notes (Markdown)
  --url URL    Release page
  --mac-arch   Processor of the Mac package (default: arm64, the only one released;
               test-update.sh uses the other one on an Intel Mac)

Needs jq and OpenSSL 3. Exit codes: 0 success, 1 failure, 2 usage error, 3 missing package
USAGE
}

version='' dir='' key='' notes='' url='' mac_arch=arm64
while [[ $# -gt 0 ]]; do
    case "$1" in
        --help | -h) usage; exit 0 ;;
        --version) version="${2:?--version needs a value}"; shift 2 ;;
        --dir) dir="${2:?--dir needs a value}"; shift 2 ;;
        --key) key="${2:?--key needs a value}"; shift 2 ;;
        --notes) notes="${2:?--notes needs a value}"; shift 2 ;;
        --url) url="${2:?--url needs a value}"; shift 2 ;;
        --mac-arch) mac_arch="${2:?--mac-arch needs a value}"; shift 2 ;;
        *) usage >&2; exit 2 ;;
    esac
done
if [[ $mac_arch != arm64 && $mac_arch != amd64 ]]; then usage >&2; exit 2; fi
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || ! -d $dir || ! -f $key ]]; then usage >&2; exit 2; fi

sha256() {
    if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

packages='[]'
add() {
    local target=$1 file=$2
    if [[ ! -f $dir/$file ]]; then
        echo "make-manifest.sh: missing $dir/$file" >&2
        exit 3
    fi
    packages="$(jq -c --arg target "$target" --arg file "$file" --arg sha256 "$(sha256 "$dir/$file")" \
        --argjson size "$(wc -c <"$dir/$file" | tr -d ' ')" \
        '. + [{target: $target, file: $file, size: $size, sha256: $sha256}]' <<<"$packages")"
}
add "macos-$mac_arch" "Switchyard-$version.pkg"
for desktop in gnome kde; do
    for arch in amd64 arm64; do
        add "linux-$desktop-$arch" "switchyard-${desktop}_${version}_$arch.deb"
    done
done

jq -n --arg version "$version" --arg url "$url" --arg published_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --rawfile notes "${notes:-/dev/null}" --argjson packages "$packages" \
    '{version: $version, notes: $notes, url: $url, published_at: $published_at, packages: $packages}' \
    >"$dir/update.json"
openssl pkeyutl -sign -rawin -inkey "$key" -in "$dir/update.json" -out "$dir/update.json.sig"
