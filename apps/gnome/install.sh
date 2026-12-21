#!/usr/bin/env bash
# Installs the GNOME app into DESTDIR, laid out for a .deb (/usr/bin, /usr/share/...).
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: install.sh DESTDIR [PREFIX]

  DESTDIR   Staging root, for example the directory a .deb is assembled in
  PREFIX    Install prefix inside DESTDIR (default /usr)

Run `cargo build --release` in apps/gnome first. The binary is taken from
$CARGO_TARGET_DIR/release/switchyard, or apps/gnome/target/release/switchyard.

Installs: bin/switchyard, the .desktop file, the hicolor scalable icon (from branding/),
the AppStream metainfo and the polkit policy.

Exit codes: 0 success, 1 failure, 2 usage error, 3 missing input
USAGE
}

case "${1:-}" in -h | --help) usage; exit 0 ;; esac
if [[ $# -lt 1 || $# -gt 2 ]]; then usage >&2; exit 2; fi
destdir=$1
prefix=${2:-/usr}

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
target_dir="${CARGO_TARGET_DIR:-$here/target}"
binary="$target_dir/release/switchyard"
icon="$repo_root/branding/switchyard-icon.svg"
app_id=com.rcsslabs.switchyard

for input in "$binary" "$icon" "$here/data/$app_id.desktop" "$here/data/$app_id.metainfo.xml" "$here/data/$app_id.policy"; do
    if [[ ! -f $input ]]; then
        echo "install.sh: missing $input (did you run cargo build --release?)" >&2
        exit 3
    fi
done

if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$here/data/$app_id.desktop"
fi

install -D -m 0755 "$binary" "$destdir$prefix/bin/switchyard"
install -D -m 0644 "$here/data/$app_id.desktop" "$destdir$prefix/share/applications/$app_id.desktop"
install -D -m 0644 "$icon" "$destdir$prefix/share/icons/hicolor/scalable/apps/$app_id.svg"
install -D -m 0644 "$here/data/$app_id.metainfo.xml" "$destdir$prefix/share/metainfo/$app_id.metainfo.xml"
install -D -m 0644 "$here/data/$app_id.policy" "$destdir$prefix/share/polkit-1/actions/$app_id.policy"
echo "Installed Switchyard (GNOME) into $destdir$prefix"
