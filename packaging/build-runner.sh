#!/usr/bin/env bash
#
# Cross-compiles Switchyard Runner for remote Linux hosts. The binaries are static
# (musl), so one file per architecture runs on any distribution. `yard host add`
# copies the right one to the remote host.

set -euo pipefail

if [[ ${1:-} == --help || ${1:-} == -h || $# -ne 1 ]]; then
    cat <<'USAGE'
Usage: build-runner.sh OUTPUT_DIR

Writes switchyard-runner-linux-amd64 and switchyard-runner-linux-arm64.
Needs rustup; installs the two musl targets if they are missing.

Exit codes: 0 success, 1 build failure, 2 usage error
USAGE
    [[ ${1:-} == --help || ${1:-} == -h ]] && exit 0
    exit 2
fi

mkdir -p "$1"
output_dir="$(cd "$1" && pwd)"
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
unset MACOSX_DEPLOYMENT_TARGET

cd "$repo_root"
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
# Rust ships a linker and musl itself, so no cross toolchain is needed.
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld

for pair in x86_64:amd64 aarch64:arm64; do
    triple="${pair%%:*}-unknown-linux-musl"
    cargo build --release --locked -p switchyard-runner --target "$triple" \
        --config 'profile.release.strip="symbols"' --config 'profile.release.build-override.strip="none"'
    install -m 0755 "$target_dir/$triple/release/switchyard-runner" \
        "$output_dir/switchyard-runner-linux-${pair##*:}"
done
