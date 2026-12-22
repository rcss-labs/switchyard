#!/usr/bin/env bash
#
# Builds a self-contained tmux for the app bundle. Homebrew's tmux can't be
# copied: it links Homebrew libraries and only runs on the macOS version it was
# built on. This one links libevent statically and otherwise only system libraries.

set -euo pipefail

readonly TMUX_VERSION=3.8a
readonly TMUX_SHA256=fabf29af2d69e2760f3d07aed912f281907290a25ec4459e31e4b8cff154d0c9
readonly LIBEVENT_VERSION=2.1.13
readonly LIBEVENT_SHA256=f7e9383b8c0baa81b687e5b5eecc01beefaf1b19b64151d95ed61647fe7a315c

usage() {
    cat <<'USAGE'
Usage: build-tmux.sh <output-directory>

Writes tmux, tmux-LICENSE and libevent-LICENSE to <output-directory>.

Environment:
  MACOSX_DEPLOYMENT_TARGET  Oldest macOS to support (default: 15.0)

Exit codes: 0 success, 1 build failure, 2 usage error, 3 checksum mismatch,
4 unexpected library dependency
USAGE
}

if [[ ${1:-} == --help || ${1:-} == -h ]]; then usage; exit 0; fi
if [[ $# -ne 1 ]]; then usage >&2; exit 2; fi

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-15.0}"
mkdir -p "$1"
output_dir="$(cd "$1" && pwd)"
work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT
jobs="$(sysctl -n hw.ncpu)"

fetch() {
    local url=$1 sha256=$2 name=$3
    curl --fail --silent --show-error --location --proto '=https' --output "$work_dir/$name.tar.gz" "$url"
    if ! printf '%s  %s\n' "$sha256" "$work_dir/$name.tar.gz" | shasum -a 256 --check --status; then
        printf 'build-tmux.sh: checksum mismatch for %s\n' "$url" >&2
        exit 3
    fi
    mkdir "$work_dir/$name"
    tar -xzf "$work_dir/$name.tar.gz" -C "$work_dir/$name" --strip-components 1
}

fetch "https://github.com/libevent/libevent/releases/download/release-$LIBEVENT_VERSION-stable/libevent-$LIBEVENT_VERSION-stable.tar.gz" "$LIBEVENT_SHA256" libevent
fetch "https://github.com/tmux/tmux/releases/download/$TMUX_VERSION/tmux-$TMUX_VERSION.tar.gz" "$TMUX_SHA256" tmux

(
    cd "$work_dir/libevent"
    ./configure --quiet --prefix="$work_dir/prefix" --disable-shared --enable-static \
        --disable-openssl --disable-samples --disable-libevent-regress
    make -s -j"$jobs"
    make -s install
) >"$work_dir/libevent.log" 2>&1 || { tail -40 "$work_dir/libevent.log" >&2; exit 1; }

(
    cd "$work_dir/tmux"
    # PKG_CONFIG=false keeps configure from finding Homebrew libraries.
    PKG_CONFIG=false \
        LIBEVENT_CORE_CFLAGS="-I$work_dir/prefix/include" \
        LIBEVENT_CORE_LIBS="$work_dir/prefix/lib/libevent_core.a" \
        LIBNCURSES_CFLAGS=" " LIBNCURSES_LIBS="-lncurses" \
        ./configure --quiet --disable-utf8proc --disable-jemalloc --sysconfdir=/etc
    make -s -j"$jobs"
) >"$work_dir/tmux.log" 2>&1 || { tail -40 "$work_dir/tmux.log" >&2; exit 1; }

if otool -L "$work_dir/tmux/tmux" | tail -n +2 | grep -v -E '^[[:space:]]+/(usr/lib|System)/'; then
    printf 'build-tmux.sh: tmux links libraries that are not part of macOS\n' >&2
    exit 4
fi

install -m 0755 "$work_dir/tmux/tmux" "$output_dir/tmux"
install -m 0644 "$work_dir/tmux/COPYING" "$output_dir/tmux-LICENSE"
install -m 0644 "$work_dir/libevent/LICENSE" "$output_dir/libevent-LICENSE"
"$output_dir/tmux" -V
