#!/usr/bin/env bash
# The real OpenCode, in a container of its own, against a stand-in for a model provider.
set -euo pipefail

name=sy-opencode-real
image=$name:trial
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
files=$root/scripts/opencode-real
recordings=$root/crates/yard/tests/fixtures/opencode
folder=${TMPDIR:-/tmp}/$name

usage() {
  cat <<U
usage: scripts/opencode-real.sh [run | test | down [--keep-image] | check | -h|--help] [--keep-image]

Tries the real OpenCode 2 (the version and checksum are in opencode-real/Dockerfile) with no
account and no key.

  run (the default)  builds the image, which is the only time the network is used; starts a
                     container with --network none, a home of its own and no mount; runs
                     opencode-real/record.sh in it, which drives OpenCode against provider.py;
                     copies the recorded events to crates/yard/tests/fixtures/opencode; then
                     does down.
  test               builds the image, and the Core and yard of this checkout as Linux programs in
                     a container of the Rust toolchain (whatever this computer is); starts a
                     container with --network none and no mount; copies in the binaries, the
                     provider, a fake Codex and opencode-real/session.py; runs the scenario
                     there: OpenCode from the first message to the stop, through Core and yard
                     run, a switch to the fake Codex and back, then in a repository and a
                     worktree of it with a configuration of their own. Prints "ok" or "FAILED"
                     per check; exit 1 when one failed. Then does down.
  down               removes the container, the image (unless --keep-image), the volumes of the
                     build and the folder $folder.
  check              fails when something of the above is left.

Nothing is installed on this computer. Needs Docker.
Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here.
U
}

left() {
  docker ps -a --filter "name=^$name" --format 'container {{.Names}}'
  docker images "$name" --format 'image {{.Repository}}:{{.Tag}}'
  docker volume ls --filter "name=^$name" --format 'volume {{.Name}}'
  if [[ -e $folder ]]; then echo "folder $folder"; fi
}

down() {
  local ids
  ids=$(docker ps -aq --filter "name=^$name")
  # shellcheck disable=SC2086 # one argument for each container.
  [[ -z $ids ]] || docker rm -fv $ids >/dev/null
  if [[ ${1:-} != --keep-image ]] && docker image inspect "$image" >/dev/null 2>&1; then
    docker rmi "$image" >/dev/null
  fi
  local volume
  for volume in "$name-target" "$name-cargo"; do
    docker volume rm "$volume" >/dev/null 2>&1 || true
  done
  rm -rf "$folder"
}

# The Core and yard that the container runs are Linux programs, whatever this computer is: they
# are built in a container of the Rust toolchain. Its target and its cargo home are volumes, which
# `down` removes; the programs are copied out to the folder.
build_linux_programs() {
  mkdir -p "$folder/bin"
  docker run --rm -v "$root:/src:ro" -v "$name-target:/cargo-target" -v "$name-cargo:/cargo-home" \
    -e CARGO_BUILD_JOBS=4 -e CARGO_TARGET_DIR=/cargo-target -e CARGO_HOME=/cargo-home \
    -w /src rust:1.94.1-trixie cargo build --locked -p switchyard-core -p yard
  local program
  for program in switchyard-core yard; do
    docker run --rm -v "$name-target:/cargo-target:ro" --entrypoint cat "$image" \
      "/cargo-target/debug/$program" > "$folder/bin/$program"
    chmod 755 "$folder/bin/$program"
  done
}

check() {
  local found
  found=$(left)
  if [[ -n $found ]]; then
    printf 'opencode-real: left behind:\n%s\n' "$found" >&2
    return 1
  fi
  echo "opencode-real: nothing left"
}

test_run() {
  local keep=${1:-} status=0
  down --keep-image
  trap 'down '"$keep" EXIT
  trap 'exit 130' INT TERM
  docker build -t "$image" "$files"
  build_linux_programs
  docker run -d --init --name "$name" --network none "$image" >/dev/null
  docker exec "$name" mkdir -p /home/tester/switchyard /home/tester/.config/opencode /home/tester/fakebin
  docker cp "$folder/bin/switchyard-core" "$name:/home/tester/switchyard/switchyard-core"
  docker cp "$folder/bin/yard" "$name:/home/tester/switchyard/yard"
  docker cp "$files/provider.py" "$name:/home/tester/provider.py"
  docker cp "$files/session.py" "$name:/home/tester/session.py"
  docker cp "$files/fake-codex.py" "$name:/home/tester/fakebin/codex"
  docker cp "$files/opencode.jsonc" "$name:/home/tester/.config/opencode/opencode.jsonc"
  docker exec "$name" mkdir -p /home/tester/logs
  docker exec "$name" python3 -I /home/tester/session.py || status=$?
  return "$status"
}

run() {
  local keep=${1:-} status=0
  down --keep-image
  trap 'down '"$keep" EXIT
  trap 'exit 130' INT TERM
  docker build -t "$image" "$files"
  # --init reaps what ends, so that a stopped server does not stay as a zombie.
  docker run -d --init --name "$name" --network none "$image" >/dev/null
  docker exec "$name" mkdir -p /home/tester/.config/opencode
  docker cp "$files/provider.py" "$name:/home/tester/provider.py"
  docker cp "$files/record.sh" "$name:/home/tester/record.sh"
  docker cp "$files/opencode.jsonc" "$name:/home/tester/.config/opencode/opencode.jsonc"
  docker exec "$name" bash /home/tester/record.sh || status=1
  mkdir -p "$folder" "$recordings"
  docker cp "$name:/home/tester/out/." "$folder/out"
  cp "$folder"/out/*.jsonl "$recordings/"
  return "$status"
}

keep=""
command=run
for argument in "$@"; do
  case $argument in
    run | test | down | check) command=$argument ;;
    --keep-image) keep=--keep-image ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
command -v docker >/dev/null || { echo "opencode-real: Docker is needed" >&2; exit 3; }
case $command in
  run) run "$keep" ;;
  test) test_run "$keep" ;;
  down) down "$keep" ;;
  check) check ;;
esac
