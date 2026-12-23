#!/usr/bin/env bash
#
# Builds Switchyard-<version>.pkg: the app with yard and Core inside, plus
# the login service that runs Core.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd)"
readonly script_dir repo_root
readonly IDENTIFIER=com.rcsslabs.switchyard.pkg

usage() {
    cat <<'USAGE'
Usage: build-pkg.sh [--version X.Y.Z] [--arch arm64|x86_64] [--output DIR] [--help]

Builds the Rust binaries and the app, then DIR/Switchyard-<version>.pkg
(default: <repo>/target/pkg). Installs nothing. The default version is the one in Cargo.toml.
The package is for the processor of this Mac, or for the one of --arch.

Environment:
  APP_SIGN_IDENTITY        "Developer ID Application: ..." (default: ad-hoc)
  INSTALLER_SIGN_IDENTITY  "Developer ID Installer: ..."   (default: unsigned)
  NOTARY_PROFILE           notarytool keychain profile; needs both identities
  SWITCHYARD_APP           Use this prebuilt Switchyard.app
  SWITCHYARD_BIN_SOURCE    Use yard, switchyard-core and switchyard-update-helper from
                           this directory
  SWITCHYARD_RUNNER_SOURCE Use prebuilt Linux Runner binaries from this directory

Without both identities, other Macs show a Gatekeeper warning on opening it.

Exit codes: 0 success, 1 failure, 2 usage error, 3 missing build input
USAGE
}

version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$repo_root/Cargo.toml")"
output_dir="$repo_root/target/pkg"
arch="$(uname -m)"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --arch) arch="${2:?--arch needs a value}"; shift 2 ;;
        --version) version="${2:?--version needs a value}"; shift 2 ;;
        --output) output_dir="${2:?--output needs a value}"; shift 2 ;;
        --help | -h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "build-pkg.sh: version must look like 1.2.3" >&2
    exit 2
fi
case "$arch" in
    arm64) rust_target=aarch64-apple-darwin ;;
    x86_64) rust_target=x86_64-apple-darwin ;;
    *) echo "build-pkg.sh: --arch must be arm64 or x86_64" >&2; exit 2 ;;
esac
# Set only for another processor: this Mac's own build stays where other scripts expect it.
other_arch=""
if [[ $arch != "$(uname -m)" ]]; then other_arch="$arch"; fi

app_identity="${APP_SIGN_IDENTITY:--}"
installer_identity="${INSTALLER_SIGN_IDENTITY:-}"
notary_profile="${NOTARY_PROFILE:-}"
if [[ -n $notary_profile && ( $app_identity == - || -z $installer_identity ) ]]; then
    echo "build-pkg.sh: notarization needs APP_SIGN_IDENTITY and INSTALLER_SIGN_IDENTITY" >&2
    exit 2
fi

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-15.0}"
work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT

bin_source="${SWITCHYARD_BIN_SOURCE:-}"
if [[ -z $bin_source ]]; then
    cargo_args=(--release --locked --manifest-path "$repo_root/Cargo.toml" -p switchyard-core -p yard -p switchyard-update)
    bin_source="$repo_root/target/release"
    if [[ -n $other_arch ]]; then
        rustup target add "$rust_target"
        cargo_args+=(--target "$rust_target")
        bin_source="$repo_root/target/$rust_target/release"
    fi
    cargo build "${cargo_args[@]}"
fi
app_source="${SWITCHYARD_APP:-}"
if [[ -z $app_source ]]; then
    VERSION="$version" ARCH="$other_arch" make -C "$repo_root/apps/macos" app
    app_source="$repo_root/apps/macos/build/Switchyard.app"
fi
for input in "$bin_source/yard" "$bin_source/switchyard-core" "$bin_source/switchyard-update-helper" \
    "$app_source/Contents/Info.plist"; do
    if [[ ! -e $input ]]; then
        echo "build-pkg.sh: missing $input" >&2
        exit 3
    fi
done

root="$work_dir/root"
app="$root/Applications/Switchyard.app"
mkdir -p "$root/Applications" "$root/Library/LaunchAgents"
ditto "$app_source" "$app"
mkdir -p "$app/Contents/Helpers"
install -m 0755 "$bin_source/yard" "$bin_source/switchyard-core" "$bin_source/switchyard-update-helper" \
    "$app/Contents/Helpers/"
for program in "$app/Contents/MacOS/Switchyard" "$app/Contents/Helpers/"*; do
    if ! lipo "$program" -verify_arch "$arch"; then
        echo "build-pkg.sh: ${program##*/} is not for $arch" >&2
        exit 1
    fi
done
runner_dir="${SWITCHYARD_RUNNER_SOURCE:-}"
if [[ -z $runner_dir ]]; then
    runner_dir="$repo_root/target/runner"
    "$script_dir/../build-runner.sh" "$runner_dir"
fi
mkdir -p "$app/Contents/Resources/runner"
install -m 0755 "$runner_dir"/switchyard-runner-linux-{amd64,arm64} "$app/Contents/Resources/runner/"
install -m 0755 "$script_dir/uninstall.sh" "$app/Contents/Resources/uninstall.sh"
install -m 0644 "$script_dir/pkg/com.rcsslabs.switchyard.core.plist" "$root/Library/LaunchAgents/"

sign_args=(--force --sign "$app_identity")
if [[ $app_identity != - ]]; then sign_args+=(--options runtime --timestamp); fi
# Nested code first: signing the bundle seals what is inside it.
for helper in yard switchyard-core switchyard-update-helper; do
    codesign "${sign_args[@]}" --identifier "com.rcsslabs.switchyard.$helper" "$app/Contents/Helpers/$helper"
done
codesign "${sign_args[@]}" "$app"
codesign --verify --deep --strict "$app"

# Otherwise Installer updates whichever copy Spotlight finds, not /Applications.
cat >"$work_dir/components.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><array><dict>
    <key>RootRelativeBundlePath</key><string>Applications/Switchyard.app</string>
    <key>BundleIsRelocatable</key><false/>
    <key>BundleIsVersionChecked</key><false/>
    <key>BundleHasStrictIdentifier</key><true/>
    <key>BundleOverwriteAction</key><string>upgrade</string>
</dict></array></plist>
PLIST

pkgbuild --root "$root" --component-plist "$work_dir/components.plist" \
    --scripts "$script_dir/pkg/scripts" --identifier "$IDENTIFIER" \
    --version "$version" --ownership recommended "$work_dir/switchyard-component.pkg"

archs="$(lipo -archs "$bin_source/switchyard-core" | tr ' ' ',')"
cp "$repo_root/LICENSE" "$work_dir/LICENSE.txt"
cat >"$work_dir/distribution.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>Switchyard</title>
    <license file="LICENSE.txt"/>
    <options customize="never" require-scripts="true" hostArchitectures="$archs"/>
    <domains enable_anywhere="false" enable_currentUserHome="false" enable_localSystem="true"/>
    <volume-check><allowed-os-versions><os-version min="$MACOSX_DEPLOYMENT_TARGET"/></allowed-os-versions></volume-check>
    <choices-outline><line choice="switchyard"/></choices-outline>
    <choice id="switchyard" title="Switchyard"><pkg-ref id="$IDENTIFIER"/></choice>
    <pkg-ref id="$IDENTIFIER" version="$version">switchyard-component.pkg</pkg-ref>
</installer-gui-script>
XML

mkdir -p "$output_dir"
package="$output_dir/Switchyard-$version.pkg"
product_args=(--distribution "$work_dir/distribution.xml" --package-path "$work_dir" --resources "$work_dir")
if [[ -n $installer_identity ]]; then product_args+=(--sign "$installer_identity" --timestamp); fi
productbuild "${product_args[@]}" "$package"

if [[ -n $notary_profile ]]; then
    xcrun notarytool submit "$package" --keychain-profile "$notary_profile" --wait
    xcrun stapler staple "$package"
fi
shasum -a 256 "$package"
