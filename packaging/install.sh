#!/usr/bin/env bash
#
# Developer install from a source build; users get Switchyard.pkg or the .deb.
# Installs switchyard-core and yard for the current user and registers Core as
# a user service: launchd on macOS, systemd --user on Linux.
#
# Uninstall removes the service registration and the two binaries. It never
# deletes user data (databases, worktrees, logs, settings, secrets).

set -euo pipefail

readonly EXIT_OK=0
readonly EXIT_FAILURE=1
readonly EXIT_USAGE=2
readonly EXIT_MISSING_BINARIES=3
readonly EXIT_UNSUPPORTED_PLATFORM=4
readonly EXIT_MISSING_TOOL=5
readonly EXIT_ROOT=6

readonly BINARIES=(switchyard-core yard)
readonly LAUNCHD_LABEL=com.rcsslabs.switchyard.core
readonly SYSTEMD_UNIT=switchyard-core.service

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN_SOURCE="${SWITCHYARD_BIN_SOURCE:-$REPO_ROOT/target/release}"
BIN_DIR="$HOME/.local/bin"

DRY_RUN=0
ACTION=install

usage() {
    cat <<'USAGE'
Usage: install.sh [--dry-run] [--uninstall] [--help]

Installs switchyard-core and yard into ~/.local/bin and enables Switchyard Core
as a user service (launchd on macOS, systemd --user on Linux).

Options:
  --dry-run     Print every action without changing anything.
  --uninstall   Stop and remove the service and the two binaries.
                User data (databases, worktrees, logs, settings) is kept.
  --help        Show this help and exit.

Environment:
  SWITCHYARD_BIN_SOURCE  Directory with the release binaries
                         (default: <repo>/target/release).

Exit codes:
  0  success
  1  unexpected failure
  2  usage error
  3  release binaries not found
  4  unsupported platform
  5  required tool not found
  6  refused to run as root
USAGE
}

die() {
    local code=$1
    shift
    printf 'install.sh: %s\n' "$*" >&2
    exit "$code"
}

# Runs a command, or prints it under --dry-run.
do_run() {
    if [[ $DRY_RUN -eq 1 ]]; then
        printf '[dry-run] %s\n' "$*"
    else
        "$@"
    fi
}

require_tool() {
    command -v "$1" >/dev/null 2>&1 || die "$EXIT_MISSING_TOOL" "required tool not found: $1"
}

parse_args() {
    local arg
    for arg in "$@"; do
        case "$arg" in
            --dry-run) DRY_RUN=1 ;;
            --uninstall) ACTION=uninstall ;;
            --help | -h)
                usage
                exit "$EXIT_OK"
                ;;
            *)
                usage >&2
                die "$EXIT_USAGE" "unknown option: $arg"
                ;;
        esac
    done
}

check_binaries() {
    local bin missing=0
    for bin in "${BINARIES[@]}"; do
        if [[ ! -x "$BIN_SOURCE/$bin" ]]; then
            printf 'install.sh: missing executable: %s\n' "$BIN_SOURCE/$bin" >&2
            missing=1
        fi
    done
    if [[ $missing -eq 1 ]]; then
        die "$EXIT_MISSING_BINARIES" "build first with 'cargo build --release -p switchyard-core -p yard', or set SWITCHYARD_BIN_SOURCE"
    fi
}

copy_binaries() {
    local bin
    for bin in "${BINARIES[@]}"; do
        do_run install -m 0755 "$BIN_SOURCE/$bin" "$BIN_DIR/$bin"
    done
}

remove_binaries() {
    local bin
    for bin in "${BINARIES[@]}"; do
        remove_file "$BIN_DIR/$bin"
    done
}

remove_file() {
    if [[ -e $1 ]]; then
        do_run rm -f "$1"
    else
        printf 'not present, skipping: %s\n' "$1"
    fi
}

# Renders the launchd plist. launchd does not expand "~", so __HOME__ is
# replaced with the absolute home directory before the file is installed.
render_plist() {
    local template=$1 dest=$2 content staged
    content="$(<"$template")"
    content="${content//__HOME__/$HOME}"
    staged="$(mktemp)"
    printf '%s\n' "$content" >"$staged"
    if ! plutil -lint "$staged" >/dev/null; then
        rm -f "$staged"
        die "$EXIT_FAILURE" "rendered plist is invalid: $template"
    fi
    if [[ $DRY_RUN -eq 1 ]]; then
        printf '[dry-run] write rendered plist to %s\n' "$dest"
    else
        install -m 0644 "$staged" "$dest"
    fi
    rm -f "$staged"
}

install_macos() {
    require_tool launchctl
    require_tool plutil
    local uid plist_dest="$HOME/Library/LaunchAgents/$LAUNCHD_LABEL.plist"
    uid="$(id -u)"

    check_binaries
    do_run mkdir -p "$BIN_DIR" "$HOME/Library/LaunchAgents" "$HOME/Library/Logs/Switchyard"
    copy_binaries
    render_plist "$SCRIPT_DIR/macos/$LAUNCHD_LABEL.plist" "$plist_dest"

    # Replace an already-loaded agent so reinstalling picks up the new files.
    # AbandonProcessGroup keeps agent tmux sessions running across the restart.
    if launchctl print "gui/$uid/$LAUNCHD_LABEL" >/dev/null 2>&1; then
        do_run launchctl bootout "gui/$uid/$LAUNCHD_LABEL"
    fi
    do_run launchctl enable "gui/$uid/$LAUNCHD_LABEL"
    do_run launchctl bootstrap "gui/$uid" "$plist_dest"
}

install_linux() {
    require_tool systemctl
    local unit_src="$SCRIPT_DIR/linux/$SYSTEMD_UNIT"
    local unit_dir="$HOME/.config/systemd/user"

    if [[ ! -f $unit_src ]]; then
        die "$EXIT_FAILURE" "unit file not found: $unit_src"
    fi
    check_binaries
    do_run mkdir -p "$BIN_DIR" "$unit_dir"
    copy_binaries
    do_run install -m 0644 "$unit_src" "$unit_dir/$SYSTEMD_UNIT"
    do_run systemctl --user daemon-reload
    do_run systemctl --user enable --now "$SYSTEMD_UNIT"
}

uninstall_macos() {
    require_tool launchctl
    local uid plist_dest="$HOME/Library/LaunchAgents/$LAUNCHD_LABEL.plist"
    uid="$(id -u)"

    if launchctl print "gui/$uid/$LAUNCHD_LABEL" >/dev/null 2>&1; then
        do_run launchctl bootout "gui/$uid/$LAUNCHD_LABEL"
    fi
    remove_file "$plist_dest"
    remove_binaries
}

uninstall_linux() {
    require_tool systemctl
    local unit_path="$HOME/.config/systemd/user/$SYSTEMD_UNIT"

    if systemctl --user cat "$SYSTEMD_UNIT" >/dev/null 2>&1; then
        do_run systemctl --user disable --now "$SYSTEMD_UNIT"
    fi
    remove_file "$unit_path"
    do_run systemctl --user daemon-reload
    remove_binaries
}

report_kept_data() {
    printf '\nKept (not touched by uninstall): Switchyard data, settings, logs, worktrees and secrets.\n'
    printf 'On macOS that includes ~/Library/Application Support/Switchyard and ~/Library/Logs/Switchyard.\n'
    printf 'Agent tmux sessions, if any, were left running.\n'
}

main() {
    parse_args "$@"

    if [[ $EUID -eq 0 ]]; then
        die "$EXIT_ROOT" "run as your own user, not root: this installs a user service"
    fi

    local platform
    case "$(uname -s)" in
        Darwin) platform=macos ;;
        Linux) platform=linux ;;
        *) die "$EXIT_UNSUPPORTED_PLATFORM" "unsupported platform: $(uname -s)" ;;
    esac

    if [[ $DRY_RUN -eq 1 ]]; then
        printf 'Dry run: no changes will be made.\n'
    fi

    if [[ $ACTION == install ]]; then
        if [[ $platform == macos ]]; then install_macos; else install_linux; fi
        case ":$PATH:" in
            *":$BIN_DIR:"*) ;;
            *) printf 'note: %s is not on PATH; add it to use yard.\n' "$BIN_DIR" ;;
        esac
        printf 'Switchyard Core is %s as a user service.\n' "$([[ $DRY_RUN -eq 1 ]] && echo 'planned to be enabled' || echo 'enabled')"
    else
        if [[ $platform == macos ]]; then uninstall_macos; else uninstall_linux; fi
        report_kept_data
    fi
    exit "$EXIT_OK"
}

main "$@"
