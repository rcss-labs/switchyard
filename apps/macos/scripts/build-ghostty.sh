#!/usr/bin/env bash
#
# Builds GhosttyKit.xcframework, the embedded terminal of the Mac app, from Ghostty's source.
# Everything it needs is fetched into a work directory; nothing is installed on this Mac.

set -euo pipefail

readonly GHOSTTY_VERSION=1.4.0
readonly GHOSTTY_COMMIT=83fb95624b0439ee660c2679b43b38c8b63769cd
readonly ZIG_VERSION=0.17.0
readonly ZIG_SHA256_AARCH64=b607e9b9234790a008116ae5bdb71c6243b84b9fb42a53a9e70fde41c06c536a
readonly ZIG_SHA256_X86_64=4f9a1c5269aa17ebda5e6d3c2b89d6cbf36f7d2b22a0306e9ab98f25f95529c6

usage() {
    cat <<'USAGE'
Usage: build-ghostty.sh [--if-changed] [--jobs N] [--work DIR] [output-directory]

Writes GhosttyKit.xcframework (Apple silicon and Intel) and ghostty-LICENSE to the output
directory (default: apps/macos/.ghostty). Needs Xcode, and some minutes the first time.

  --if-changed  Do nothing when the output was made by this script and these patches
  --jobs N      Compile with N jobs (default: one per processor)
  --work DIR    Keep Zig, the source and the build cache here, to build again faster
                (default: a temporary directory, removed afterwards)

Exit codes: 0 success, 1 build failure, 2 usage error, 3 checksum or commit mismatch
USAGE
}

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
jobs="$(sysctl -n hw.ncpu)"
work_dir=""
output_dir=""
if_changed=false
while (($# > 0)); do
    case "$1" in
        --help | -h) usage; exit 0 ;;
        --if-changed) if_changed=true; shift ;;
        --jobs) jobs="${2:?--jobs needs a number}"; shift 2 ;;
        --work) work_dir="${2:?--work needs a directory}"; shift 2 ;;
        -*) usage >&2; exit 2 ;;
        *) if [[ -n $output_dir ]]; then usage >&2; exit 2; fi; output_dir="$1"; shift ;;
    esac
done
if [[ ! $jobs =~ ^[1-9][0-9]*$ ]]; then usage >&2; exit 2; fi

output_dir="${output_dir:-$script_dir/../.ghostty}"
mkdir -p "$output_dir"
output_dir="$(cd "$output_dir" && pwd)"

# Says what the library was made from. Not by age: a library from a cache is older than its checkout.
stamp="$output_dir/built-from"
made_from="$(cat "$script_dir/build-ghostty.sh" "$script_dir"/ghostty/*.patch | shasum -a 256 | cut -d ' ' -f 1)"
if $if_changed && [[ -d $output_dir/GhosttyKit.xcframework && $(cat "$stamp" 2>/dev/null || true) == "$made_from" ]]; then
    exit 0
fi
rm -f "$stamp"

if [[ -z $work_dir ]]; then
    work_dir="$(mktemp -d)"
    trap 'rm -rf "$work_dir"' EXIT
fi
mkdir -p "$work_dir"
work_dir="$(cd "$work_dir" && pwd)"

case "$(uname -m)" in
    arm64) zig_arch=aarch64; zig_sha256=$ZIG_SHA256_AARCH64 ;;
    x86_64) zig_arch=x86_64; zig_sha256=$ZIG_SHA256_X86_64 ;;
    *) echo "build-ghostty.sh: unknown processor $(uname -m)" >&2; exit 1 ;;
esac
zig_name="zig-$zig_arch-macos-$ZIG_VERSION"
zig="$work_dir/$zig_name/zig"
if [[ ! -f $work_dir/$zig_name.tar.xz ]]; then
    curl --fail --silent --show-error --location --proto '=https' --output "$work_dir/$zig_name.tar.xz" \
        "https://ziglang.org/download/$ZIG_VERSION/$zig_name.tar.xz"
fi
if ! printf '%s  %s\n' "$zig_sha256" "$work_dir/$zig_name.tar.xz" | shasum -a 256 --check --status; then
    echo "build-ghostty.sh: checksum mismatch for Zig: $work_dir/$zig_name.tar.xz" >&2
    exit 3
fi
# Unpacked anew each time, so that what runs is what was checked.
rm -rf "${work_dir:?}/$zig_name"
tar -xJf "$work_dir/$zig_name.tar.xz" -C "$work_dir"

source_dir="$work_dir/ghostty-$GHOSTTY_VERSION"
if [[ ! -d $source_dir ]]; then
    git init --quiet "$source_dir"
    git -C "$source_dir" fetch --quiet --depth 1 https://github.com/ghostty-org/ghostty.git "$GHOSTTY_COMMIT"
    git -C "$source_dir" checkout --quiet --detach FETCH_HEAD
fi
if [[ $(git -C "$source_dir" rev-parse HEAD) != "$GHOSTTY_COMMIT" ]]; then
    echo "build-ghostty.sh: $source_dir is not Ghostty $GHOSTTY_VERSION" >&2
    exit 3
fi
git -C "$source_dir" reset --quiet --hard
for patch in "$script_dir"/ghostty/*.patch; do
    git -C "$source_dir" apply "$patch"
done

# No crash reports to Sentry, no translations, and none of the files of Ghostty's own app.
# Zig checks its packages against the hashes in the pinned source.
(
    cd "$source_dir"
    export ZIG_GLOBAL_CACHE_DIR="$work_dir/zig-global"
    "$zig" build -j"$jobs" --cache-dir "$work_dir/zig-local" \
        --prefix "$work_dir/prefix" \
        -Dversion-string="$GHOSTTY_VERSION" -Doptimize=ReleaseFast -Dstrip=true \
        -Dsentry=false -Di18n=false \
        -Demit-xcframework=true -Dxcframework-target=universal \
        -Demit-macos-app=false -Demit-exe=false -Demit-docs=false -Demit-webdata=false \
        -Demit-helpgen=false -Demit-themes=false -Demit-terminfo=false -Demit-termcap=false
)

rm -rf "$output_dir/GhosttyKit.xcframework"
ditto "$source_dir/macos/GhosttyKit.xcframework" "$output_dir/GhosttyKit.xcframework"

# Older Swift tools take a static library only when its name starts with "lib".
framework="$output_dir/GhosttyKit.xcframework"
library="$(plutil -extract AvailableLibraries.0.LibraryPath raw "$framework/Info.plist")"
if [[ $library != lib* ]]; then
    platform="$(plutil -extract AvailableLibraries.0.LibraryIdentifier raw "$framework/Info.plist")"
    mv "$framework/$platform/$library" "$framework/$platform/libghostty.a"
    for key in LibraryPath BinaryPath; do
        plutil -replace "AvailableLibraries.0.$key" -string libghostty.a "$framework/Info.plist"
    done
fi

# The licences of Ghostty and of every package its build used.
{
    cat "$source_dir/LICENSE"
    for package in "$work_dir"/zig-global/p/*.tar.gz; do
        while IFS= read -r licence; do
            printf '\n\n======== %s ========\n\n' "${licence#*/}"
            tar -xzOf "$package" "$licence"
        done < <(tar -tzf "$package" | grep -iE '^[^/]+/(licen[sc]e|copying|copyright|ofl|authors)([-._](md|txt|mit|apache|bsd)[^/]*|[-_][^/.]*)?$' || true)
    done
} > "$output_dir/ghostty-LICENSE"
printf '%s\n' "$made_from" > "$stamp"
du -sh "$output_dir/GhosttyKit.xcframework"
