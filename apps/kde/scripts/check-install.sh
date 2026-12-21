#!/usr/bin/env bash
# Verifies the install contract packaging/linux relies on: a Release build installed with DESTDIR contains the
# executable, a valid desktop file, the icon, the KNotifications file and valid AppStream metainfo, and the
# desktop file id matches the id used for notifications. Runs in the build container.
set -euo pipefail
cd "$(dirname "$0")/.."
build=/tmp/sy-install-build
stage=/tmp/sy-stage
rm -rf "$build" "$stage"
cmake -S . -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=OFF
cmake --build "$build"
DESTDIR="$stage" cmake --install "$build"
fail() { echo "FAIL: $*" >&2; exit 1; }
[ -x "$stage/usr/bin/switchyard" ] || fail "missing /usr/bin/switchyard"
desktop="$stage/usr/share/applications/com.rcsslabs.switchyard.desktop"
[ -f "$desktop" ] || fail "missing desktop file"
desktop-file-validate "$desktop"
[ -f "$stage/usr/share/icons/hicolor/scalable/apps/com.rcsslabs.switchyard.svg" ] || fail "missing icon"
rc="$stage/usr/share/knotifications6/switchyard.notifyrc"
[ -f "$rc" ] || fail "missing notifyrc"
grep -q '^DesktopEntry=com.rcsslabs.switchyard$' "$rc" || fail "notifyrc DesktopEntry does not match the desktop file id"
metainfo="$stage/usr/share/metainfo/com.rcsslabs.switchyard.metainfo.xml"
[ -f "$metainfo" ] || fail "missing metainfo"
appstreamcli validate --no-net "$metainfo"
# runtime-depends.txt: one package per line, no blanks or comments
grep -Eqv '^[a-z0-9][a-z0-9+.-]+$' runtime-depends.txt && fail "runtime-depends.txt has malformed lines" || true
# The binary must not need Qt private ABI packages: they pin one exact Qt build and would make the .deb
# uninstallable after any Qt security update. dpkg-shlibdeps reports them as "*-private-abi (= x.y.z)".
shlib=/tmp/sy-shlibdeps
rm -rf "$shlib"; mkdir -p "$shlib/debian"
printf 'Source: switchyard-kde\n\nPackage: switchyard-kde\nArchitecture: any\n' > "$shlib/debian/control"
deps=$(cd "$shlib" && dpkg-shlibdeps -O -e"$stage/usr/bin/switchyard" 2>&1) || { echo "$deps" >&2; fail "dpkg-shlibdeps failed"; }
echo "$deps" | grep -q 'private-abi' && { echo "$deps" >&2; fail "binary depends on Qt private ABI"; }
echo "install contract OK"
(cd "$stage" && find . -type f | sort)
