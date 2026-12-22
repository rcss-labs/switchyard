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
usage: [RR_CORE=mac] scripts/remote-real.sh [build|up|run [ROW...]|down|all]
  build   build the image and the Linux binaries (HEAVY=<wrapper> runs docker through it)
  up      start the three containers
  run     run the rows (all, or the named ones) and print the table
  down    remove the containers, the network and the temporary key
  all     build, up, run, down (default)
RR_CORE=mac: Core and `yard run` on this Mac instead of in a container, as an owner has them, with
a home, data folder, sockets and ssh configuration of their own below $RR_STATE. The host stays
without a way out: a third container passes 127.0.0.1:<port> on to its sshd. Needs cargo and
$RR_PYTHON, a python3 with pyte. RR_STATE has to be short (a socket address has 104 bytes).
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

side="${RR_CORE:-linux}"
case "$side" in linux|mac) ;; *) usage >&2; exit 64 ;; esac
lab="$state/mac"

# RR_SRC: the tree to build and test (default: this one).
src="${RR_SRC:-$root}"

build() {
  d build -q -f "$root/scripts/remote-real/Dockerfile" -t "$image" "$root/scripts/remote-real" >/dev/null
  d build -q -f "$root/scripts/e2e-linux.Dockerfile" -t "$build_image" "$root" >/dev/null 2>&1 || true
  d run --rm --cpus 2 --name sy-rr-build -v "$src":/src -v "$bin":/out -w /src \
    -e CARGO_TARGET_DIR=/tmp/target "$build_image" bash -c \
    'cargo build -q -p switchyard-core -p yard -p switchyard-runner && cp -f /tmp/target/debug/switchyard-core /tmp/target/debug/yard /tmp/target/debug/switchyard-runner /out/'
  if [[ $side == mac ]]; then
    (cd "$src" && $HEAVY cargo build -q -p switchyard-core -p yard)
    mkdir -p "$lab/bin"
    for b in switchyard-core yard; do
      /bin/rm -f "$lab/bin/$b"; cp "${CARGO_TARGET_DIR:-$src/target}/debug/$b" "$lab/bin/$b"
    done
  fi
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
  # An address range that is not a private one: Codex's proxy opens no approved host at such an address.
  d network create --internal --subnet "${RR_SUBNET:-25.77.77.0/24}" "$net" >/dev/null
  /bin/rm -rf "$state/key"; mkdir -p "$state/key"
  ssh-keygen -q -t ed25519 -N '' -C 'remote-real test key' -f "$state/key/id_ed25519"
  chmod 644 "$state/key/id_ed25519"   # only this test's key; the container copies it with mode 600
  run_c sy-rr-api --network-alias files.example.test -v "$root/scripts/remote-real":/rr:ro "$image" python3 /rr/stub_api.py --port 8080
  # bubblewrap (the sandbox of both CLIs, docs/sandbox.md) needs user namespaces, which the default
  # container profile forbids; a real host allows them.
  run_c sy-rr-host --security-opt seccomp=unconfined --security-opt systempaths=unconfined -v "$bin":/opt/sy:ro -v "$bin/old":/opt/sy-old:ro -v "$root/scripts/remote-real":/rr:ro \
    -v "$state/key/id_ed25519.pub":/rr-key.pub:ro "$image" bash /rr/host-start.sh
  run_c sy-rr-core -v "$bin":/opt/sy:ro -v "$root/scripts/remote-real":/rr:ro \
    -v "$state/key":/rr-key:ro -v "$out":/out "$image" bash /rr/core-start.sh
  local i
  for i in $(seq 1 60); do
    if d exec sy-rr-host test -e /tmp/host-ready 2>/dev/null && d exec sy-rr-core test -e /tmp/core-ready 2>/dev/null; then
      [[ $side != mac ]] || mac_door
      return 0
    fi
    sleep 1
  done
  echo "containers did not become ready" >&2
  d logs sy-rr-host 2>&1 | tail -20 >&2 || true
  d logs sy-rr-core 2>&1 | tail -20 >&2 || true
  exit 1
}

# This Mac's way to the host's sshd, and an ssh setup in which nothing of the owner's is read.
mac_door() {
  d run -d --rm --cpus 1 --name sy-rr-door -p 127.0.0.1::22 "$image" \
    socat TCP-LISTEN:22,fork,reuseaddr TCP:sy-rr-host:22 >/dev/null
  d network connect "$net" sy-rr-door
  local port; port="$(docker port sy-rr-door 22/tcp | sed -n 's/^127\.0\.0\.1://p')"
  mkdir -p "$lab/ssh" "$lab/home" "$lab/bin" "$lab/tmp"; mkdir -p -m 700 "$lab/r"
  install -m 600 "$state/key/id_ed25519" "$lab/ssh/key"
  echo "sy-rr-host $(docker exec sy-rr-host cat /etc/ssh/ssh_host_ed25519_key.pub)" > "$lab/ssh/known_hosts"
  cat > "$lab/ssh/config" <<C
Host sy-rr-host
  HostName 127.0.0.1
  Port $port
  HostKeyAlias sy-rr-host
  IdentityFile $lab/ssh/key
  IdentitiesOnly yes
  IdentityAgent none
  UserKnownHostsFile $lab/ssh/known_hosts
  GlobalKnownHostsFile /dev/null
C
  # Core takes the ssh it finds on its PATH; with -F neither ~/.ssh/config nor /etc/ssh is read.
  printf '#!/bin/sh\nexec /usr/bin/ssh -F %q "$@"\n' "$lab/ssh/config" > "$lab/bin/ssh"
  chmod 755 "$lab/bin/ssh"
}

down() {
  local c
  for c in sy-rr-door sy-rr-core sy-rr-host sy-rr-api sy-rr-build sy-rr-build-old; do d rm -f "$c" >/dev/null 2>&1 || true; done
  d network rm "$net" >/dev/null 2>&1 || true
  /bin/rm -rf "$state/key" "$lab/ssh"
}

rows() {
  if [[ $side == mac ]]; then
    PATH="$lab/bin:$PATH" RR_LAB="$lab" RR_OUT="$out" RR_AGENTS="${RR_AGENTS:-claude codex}" PYTHONDONTWRITEBYTECODE=1 \
      "${RR_PYTHON:-python3}" "$root/scripts/remote-real/rows.py" "$@"
    return
  fi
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
