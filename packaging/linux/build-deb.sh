#!/usr/bin/env bash
#
# Assembles switchyard-<desktop>_<version>_<arch>.deb from already built parts.
# To build everything from source, use build-deb-container.sh.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd)"
readonly script_dir repo_root

usage() {
    cat <<'USAGE'
Usage: build-deb.sh --desktop gnome|kde --bin-dir DIR --runner-dir DIR --app-root DIR
                    --out-dir DIR [--version X.Y.Z] [--stage-only]

  --desktop NAME   Which app the package contains
  --bin-dir DIR    Release binaries: switchyard-core, yard, switchyard-update-helper and switchyard-launcher
  --runner-dir DIR Output of packaging/build-runner.sh
  --app-root DIR   DESTDIR that the app was installed into
  --out-dir DIR    Where to write the .deb
  --version X.Y.Z  Default: the workspace version in Cargo.toml
  --stage-only     Write the package tree to DIR/root and leave packing to
                   `dpkg-deb --root-owner-group --build DIR/root`

Needs dpkg-dev on Debian or Ubuntu. Extra runtime dependencies come from
apps/<desktop>/runtime-depends.txt; library dependencies are computed.

Exit codes: 0 success, 1 failure, 2 usage error, 3 missing input
USAGE
}

desktop='' bin_dir='' runner_dir='' app_root='' out_dir='' version='' stage_only=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --help | -h) usage; exit 0 ;;
        --stage-only) stage_only=true; shift ;;
        --desktop | --bin-dir | --runner-dir | --app-root | --out-dir | --version)
            if [[ $# -lt 2 ]]; then usage >&2; exit 2; fi
            case "$1" in
                --desktop) desktop=$2 ;;
                --bin-dir) bin_dir=$2 ;;
                --runner-dir) runner_dir=$2 ;;
                --app-root) app_root=$2 ;;
                --out-dir) out_dir=$2 ;;
                --version) version=$2 ;;
            esac
            shift 2
            ;;
        *) usage >&2; exit 2 ;;
    esac
done
case "$desktop" in
    gnome) other=kde summary="GNOME" store_tool=libsecret-tools ;;
    kde) other=gnome summary="KDE" store_tool=kwallet6 ;;
    *) usage >&2; exit 2 ;;
esac
if [[ -z $bin_dir || -z $runner_dir || -z $app_root || -z $out_dir ]]; then usage >&2; exit 2; fi
version="${version:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$repo_root/Cargo.toml")}"

depends_file="$repo_root/apps/$desktop/runtime-depends.txt"
for input in "$bin_dir/switchyard-core" "$bin_dir/yard" "$bin_dir/switchyard-update-helper" \
    "$bin_dir/switchyard-launcher" "$app_root/usr/bin/switchyard" "$depends_file" \
    "$runner_dir/switchyard-runner-linux-amd64" "$runner_dir/switchyard-runner-linux-arm64"; do
    if [[ ! -f $input ]]; then
        echo "build-deb.sh: missing $input" >&2
        exit 3
    fi
done

work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT
root="$work_dir/root"
mkdir -p "$root/DEBIAN" "$work_dir/debian"
chmod 0755 "$root"
cp -a "$app_root/." "$root/"
install -D -m 0755 -t "$root/usr/bin" "$bin_dir/switchyard-core" "$bin_dir/yard"
install -D -m 0755 -t "$root/usr/lib/switchyard/runner" "$runner_dir"/switchyard-runner-linux-{amd64,arm64}
install -D -m 0755 -t "$root/usr/lib/switchyard" "$bin_dir/switchyard-update-helper"
# The desktop search helper: its service file in both packages, and this desktop's own search file.
install -D -m 0755 -t "$root/usr/lib/switchyard" "$bin_dir/switchyard-launcher"
strip --strip-unneeded "$root/usr/lib/switchyard/switchyard-launcher"
install -D -m 0644 -t "$root/usr/share/dbus-1/services" "$script_dir/launcher/com.rcsslabs.switchyard.Launcher.service"
case "$desktop" in
    kde) install -D -m 0644 "$script_dir/launcher/com.rcsslabs.switchyard.krunner.desktop" "$root/usr/share/krunner/dbusplugins/com.rcsslabs.switchyard.desktop" ;;
    gnome) install -D -m 0644 -t "$root/usr/share/gnome-shell/search-providers" "$script_dir/launcher/com.rcsslabs.switchyard.search-provider.ini" ;;
esac
install -D -m 0644 -t "$root/usr/share/polkit-1/actions" "$script_dir/com.rcsslabs.switchyard.update.policy"
# Tells the updater which of the two packages to fetch.
echo "$desktop" >"$root/usr/lib/switchyard/desktop"
chmod 0644 "$root/usr/lib/switchyard/desktop"
strip --strip-unneeded "$root/usr/bin/switchyard-core" "$root/usr/bin/yard" "$root/usr/bin/switchyard" \
    "$root/usr/lib/switchyard/switchyard-update-helper"
install -D -m 0644 "$repo_root/LICENSE" "$root/usr/share/doc/switchyard-$desktop/copyright"
mkdir -p "$root/usr/lib/systemd/user"
# The source unit points at install.sh's ~/.local/bin.
sed 's|^ExecStart=%h/\.local/bin|ExecStart=/usr/bin|' "$script_dir/switchyard-core.service" \
    >"$root/usr/lib/systemd/user/switchyard-core.service"
chmod 0644 "$root/usr/lib/systemd/user/switchyard-core.service"
install -m 0755 "$script_dir/deb/postinst" "$script_dir/deb/prerm" "$script_dir/deb/postrm" "$root/DEBIAN/"

# dpkg-shlibdeps insists on a debian/control in the working directory.
printf 'Source: switchyard\n\nPackage: switchyard-app\nArchitecture: any\n' >"$work_dir/debian/control"
libraries="$(cd "$work_dir" && dpkg-shlibdeps -O root/usr/bin/switchyard root/usr/bin/switchyard-core root/usr/bin/yard root/usr/lib/switchyard/switchyard-update-helper root/usr/lib/switchyard/switchyard-launcher | sed -n 's/^shlibs:Depends=//p')"
modules="$(sed -e 's/#.*//' -e '/^[[:space:]]*$/d' "$depends_file" | paste -sd, - | sed 's/,/, /g')"

arch="$(dpkg --print-architecture)"
cat >"$root/DEBIAN/control" <<CONTROL
Package: switchyard-$desktop
Version: $version
Architecture: $arch
Maintainer: RCSS Labs <rcss-labs@users.noreply.github.com>
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Depends: git, openssh-client, pkexec, systemd, $store_tool, $libraries${modules:+, $modules}
Provides: switchyard
Conflicts: switchyard-$other
Replaces: switchyard-$other
Section: devel
Priority: optional
Homepage: https://github.com/rcss-labs/switchyard
Description: control room for AI coding agents ($summary)
 Runs Claude Code and Codex agents side by side, each in its own workspace and
 terminal, with the credentials that you keep in Switchyard.
 .
 Includes the $summary desktop app, the Switchyard Core background service and the
 yard command-line tool.
CONTROL

mkdir -p "$out_dir"
if [[ $stage_only == true ]]; then
    cp -a "$root" "$out_dir/root"
    exit 0
fi
dpkg-deb --root-owner-group --build "$root" "$out_dir/switchyard-${desktop}_${version}_${arch}.deb"
