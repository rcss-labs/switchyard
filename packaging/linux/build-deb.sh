#!/usr/bin/env bash
#
# Builds switchyard_<version>_<arch>.deb containing switchyard-core, yard and
# the KDE app, with the systemd user unit for Core.
#
# Usage: build-deb.sh [--bin-dir DIR] [--kde-binary PATH] [--out-dir DIR] [--arch ARCH] [--help]
#
# Requires dpkg-deb (Debian or Ubuntu). Release binaries must be built first:
#   cargo build --release -p switchyard-core -p yard

set -euo pipefail

readonly EXIT_OK=0
readonly EXIT_FAILURE=1
readonly EXIT_USAGE=2
readonly EXIT_MISSING_INPUT=3
readonly EXIT_MISSING_TOOL=4

readonly PACKAGE_NAME=switchyard
readonly DEPENDS="tmux, git, openssh-client"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
BIN_DIR="$REPO_ROOT/target/release"
KDE_BINARY="$REPO_ROOT/apps/kde/build/switchyard"
OUT_DIR="$REPO_ROOT/dist"
ARCH=""

usage() {
    cat <<'USAGE'
Usage: build-deb.sh [--bin-dir DIR] [--kde-binary PATH] [--out-dir DIR] [--arch ARCH] [--help]

Builds a .deb with switchyard-core and yard (from --bin-dir), the KDE app
(from --kde-binary, installed as /usr/bin/switchyard) and the Core systemd
user unit. Runtime dependencies: tmux, git, openssh-client.

Options:
  --bin-dir DIR        Directory with release binaries (default: <repo>/target/release).
  --kde-binary PATH    Built KDE app executable (default: <repo>/apps/kde/build/switchyard).
  --out-dir DIR        Where the .deb is written (default: <repo>/dist).
  --arch ARCH          Debian architecture (default: dpkg --print-architecture).
  --help               Show this help and exit.

Exit codes:
  0  success
  1  unexpected failure
  2  usage error
  3  input file not found
  4  required tool not found
USAGE
}

die() {
    local code=$1
    shift
    printf 'build-deb.sh: %s\n' "$*" >&2
    exit "$code"
}

parse_args() {
    while [[ $# -gt 0 ]]; do
        case "$1" in
            --bin-dir)
                [[ $# -ge 2 ]] || die "$EXIT_USAGE" "--bin-dir needs a value"
                BIN_DIR="$2"
                shift 2
                ;;
            --kde-binary)
                [[ $# -ge 2 ]] || die "$EXIT_USAGE" "--kde-binary needs a value"
                KDE_BINARY="$2"
                shift 2
                ;;
            --out-dir)
                [[ $# -ge 2 ]] || die "$EXIT_USAGE" "--out-dir needs a value"
                OUT_DIR="$2"
                shift 2
                ;;
            --arch)
                [[ $# -ge 2 ]] || die "$EXIT_USAGE" "--arch needs a value"
                ARCH="$2"
                shift 2
                ;;
            --help | -h)
                usage
                exit "$EXIT_OK"
                ;;
            *)
                usage >&2
                die "$EXIT_USAGE" "unknown option: $1"
                ;;
        esac
    done
}

# Reads the version from [workspace.package] in the root Cargo.toml.
workspace_version() {
    awk '
        /^\[workspace\.package\]/ { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && /^version[[:space:]]*=/ { gsub(/"/, "", $3); print $3; exit }
    ' "$REPO_ROOT/Cargo.toml"
}

require_tool() {
    command -v "$1" >/dev/null 2>&1 || die "$EXIT_MISSING_TOOL" "required tool not found: $1"
}

require_file() {
    [[ -f $1 ]] || die "$EXIT_MISSING_INPUT" "file not found: $1"
}

main() {
    parse_args "$@"
    require_tool dpkg-deb

    if [[ -z $ARCH ]]; then
        require_tool dpkg
        ARCH="$(dpkg --print-architecture)"
    fi

    local version
    version="$(workspace_version)"
    [[ -n $version ]] || die "$EXIT_FAILURE" "could not read version from $REPO_ROOT/Cargo.toml"

    require_file "$BIN_DIR/switchyard-core"
    require_file "$BIN_DIR/yard"
    require_file "$KDE_BINARY"

    local staging
    staging="$(mktemp -d)"
    trap 'rm -rf "$staging"' EXIT

    local root="$staging/root"
    install -d "$root/DEBIAN" "$root/usr/bin" "$root/usr/lib/systemd/user" "$root/usr/share/doc/$PACKAGE_NAME"
    install -m 0755 "$BIN_DIR/switchyard-core" "$root/usr/bin/switchyard-core"
    install -m 0755 "$BIN_DIR/yard" "$root/usr/bin/yard"
    install -m 0755 "$KDE_BINARY" "$root/usr/bin/switchyard"

    # The shipped unit points at /usr/bin; the source unit uses %h/.local/bin for install.sh.
    sed 's|%h/\.local/bin|/usr/bin|g' "$SCRIPT_DIR/switchyard-core.service" \
        >"$root/usr/lib/systemd/user/switchyard-core.service"
    chmod 0644 "$root/usr/lib/systemd/user/switchyard-core.service"

    install -m 0644 "$REPO_ROOT/LICENSE" "$root/usr/share/doc/$PACKAGE_NAME/copyright"

    local installed_kib
    installed_kib="$(du -sk "$root" | cut -f1)"
    cat >"$root/DEBIAN/control" <<CONTROL
Package: $PACKAGE_NAME
Version: $version
Architecture: $ARCH
Maintainer: Switchyard maintainers
Installed-Size: $installed_kib
Depends: $DEPENDS
Section: utils
Priority: optional
Homepage: https://github.com/rcss-labs/switchyard
Description: Coordinate AI coding agents in tmux sessions
 Switchyard Core is the daemon that owns agent sessions, worktrees and
 approvals. yard is its command-line client and the KDE app is the desktop UI.
 Enable the daemon with: systemctl --user enable --now switchyard-core
CONTROL

    install -d "$OUT_DIR"
    local deb_path="$OUT_DIR/${PACKAGE_NAME}_${version}_${ARCH}.deb"
    dpkg-deb --root-owner-group --build "$root" "$deb_path"
    printf 'Built %s\n' "$deb_path"
    exit "$EXIT_OK"
}

main "$@"
