#!/usr/bin/env bash
# Proves that a remote computer works with the real Claude Code and the real Codex, the same
# way a local one does: every row of section 7 of docs/direct-terminal.md, for both CLIs.
#
#   host container  real sshd, the Runner and `yard` of this tree, the real CLIs, its own ssh key
#   api container   a small stand-in for the model APIs (stub_api.py), made-up keys only
#   core container  the real Core (SWITCHYARD_DIRECT_TERMINAL=1) and `yard run`, own data folder
#
# Nothing of the owner is used: no ~/.claude, ~/.codex, ~/.ssh, keychain or token. The only ssh
# key is made here, in a temporary folder. All containers run with --cpus 2 and are removed.
set -euo pipefail

usage() {
  cat <<'U'
usage: scripts/remote-real.sh [build|up|run [ROW...]|down|all]
  build   build the image and the Linux binaries (HEAVY=<wrapper> runs docker through it)
  up      start the three containers
  run     run the rows (all, or the named ones) and print the table
  down    remove the containers, the network and the temporary key
  all     build, up, run, down (default)
needs docker. Results: $RR_OUT/results.json (default: $RR_STATE/out).
U
}
cmd="${1:-all}"
case "$cmd" in -h|--help|help) usage; exit 0 ;; build|up|run|down|all) shift ;; *) usage >&2; exit 64 ;; esac

root="$(cd "$(dirname "$0")/.." && pwd)"
HEAVY="${HEAVY:-}"
image=switchyard-remote-real:local
build_image=switchyard-e2e-linux:local
net=sy-rr-net
state="${RR_STATE:-${TMPDIR:-/tmp}/sy-remote-real}"
bin="$state/bin"
out="${RR_OUT:-$state/out}"
mkdir -p "$state" "$bin" "$out"

# Only the heavy calls (builds and starting containers) go through the wrapper.
d() { case "$1" in build|run) $HEAVY docker "$@" ;; *) docker "$@" ;; esac; }

# RR_SRC: the tree to build and test (default: this one).
src="${RR_SRC:-$root}"

build() {
  d build -q -f "$root/scripts/remote-real/Dockerfile" -t "$image" "$root/scripts/remote-real" >/dev/null
  d build -q -f "$root/scripts/e2e-linux.Dockerfile" -t "$build_image" "$root" >/dev/null 2>&1 || true
  d run --rm --cpus 2 --name sy-rr-build -v "$src":/src -v "$bin":/out -w /src \
    -e CARGO_TARGET_DIR=/tmp/target "$build_image" bash -c \
    'cargo build -q -p switchyard-core -p yard -p switchyard-runner && cp -f /tmp/target/debug/switchyard-core /tmp/target/debug/yard /tmp/target/debug/switchyard-runner /out/'
  # A Runner of link protocol 1 (before launches were offered), for the row `old-runner`.
  local old="${RR_OLD_COMMIT:-8feea38}" olddir="$state/old-src"
  /bin/rm -rf "$olddir"; mkdir -p "$olddir" "$bin/old"
  git -C "$root" archive "$old" | tar -x -C "$olddir"
  d run --rm --cpus 2 --name sy-rr-build-old -v "$olddir":/src -v "$bin/old":/out -w /src \
    -e CARGO_TARGET_DIR=/tmp/target "$build_image" bash -c \
    'cargo build -q -p switchyard-runner && cp -f /tmp/target/debug/switchyard-runner /out/'
}

run_c() { # name, extra docker args...
  local name="$1"; shift
  d run -d --rm --cpus 2 --name "$name" --network "$net" --hostname "$name" "$@" >/dev/null
}

up() {
  down >/dev/null 2>&1 || true
  [[ -x "$bin/switchyard-core" ]] || { echo "run build first" >&2; exit 1; }
  # Internal: the containers reach each other and nothing else, so no CLI can reach a real API.
  mkdir -p "$bin/old"
  d network create --internal "$net" >/dev/null
  /bin/rm -rf "$state/key"; mkdir -p "$state/key"
  ssh-keygen -q -t ed25519 -N '' -C 'remote-real test key' -f "$state/key/id_ed25519"
  chmod 644 "$state/key/id_ed25519"   # only this test's key; the container copies it with mode 600
  run_c sy-rr-api -v "$root/scripts/remote-real":/rr:ro "$image" python3 /rr/stub_api.py --port 8080
  # bubblewrap (the sandbox of both CLIs, docs/sandbox.md) needs user namespaces, which the default
  # container profile forbids; a real host allows them.
  run_c sy-rr-host --security-opt seccomp=unconfined --security-opt systempaths=unconfined -v "$bin":/opt/sy:ro -v "$bin/old":/opt/sy-old:ro -v "$root/scripts/remote-real":/rr:ro \
    -v "$state/key/id_ed25519.pub":/rr-key.pub:ro "$image" bash /rr/host-start.sh
  run_c sy-rr-core -v "$bin":/opt/sy:ro -v "$root/scripts/remote-real":/rr:ro \
    -v "$state/key":/rr-key:ro -v "$out":/out "$image" bash /rr/core-start.sh
  local i
  for i in $(seq 1 60); do
    if d exec sy-rr-host test -e /tmp/host-ready 2>/dev/null && d exec sy-rr-core test -e /tmp/core-ready 2>/dev/null; then return 0; fi
    sleep 1
  done
  echo "containers did not become ready" >&2
  d logs sy-rr-host 2>&1 | tail -20 >&2 || true
  d logs sy-rr-core 2>&1 | tail -20 >&2 || true
  exit 1
}

down() {
  local c
  for c in sy-rr-core sy-rr-host sy-rr-api sy-rr-build sy-rr-build-old; do d rm -f "$c" >/dev/null 2>&1 || true; done
  d network rm "$net" >/dev/null 2>&1 || true
  /bin/rm -rf "$state/key"
}

rows() {
  chmod 777 "$out"
  d exec -u dev -e RR_OUT=/out -e RR_AGENTS="${RR_AGENTS:-claude codex}" sy-rr-core python3 /rr/rows.py "$@"
}

case "$cmd" in
  build) build ;;
  up) up ;;
  run) rows "$@" ;;
  down) down ;;
  all) trap down EXIT; build; up; rows "$@" ;;
esac
