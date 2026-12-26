#!/usr/bin/env bash
# The desktop search through its real parts: the installed D-Bus service file, switchyard-launcher, switchyard-core,
# yard and the KDE app, plus KRunner's own library, in the KDE build container on a private session bus, with two
# made-up agents (scripts/fake-agent.sh). e2e-launcher-inner.sh says what is proved and how. Nothing touches your real
# HOME, session bus, Core or agents.
#
# usage: apps/kde/scripts/e2e-launcher.sh      (needs docker and the image switchyard-kde-build, see Dockerfile.build)
# SY_SHOTS=DIR keeps the grabs of the app's window there. Build caches stay in the docker volumes sy-launcher-e2e-*.
set -euo pipefail

usage() { sed -n '/^# usage/,/^set /p' "$0" | sed '$d; s/^# //'; }
case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  "") ;;
  *) usage >&2; exit 64 ;;
esac

root="$(cd "$(dirname "$0")/../../.." && pwd)"
base="${SY_BUILD_IMAGE:-switchyard-kde-build}"
image=sy-launcher-e2e
container="sy-launcher-e2e-$$"
docker image inspect "$base" >/dev/null 2>&1 || { echo "no image $base: build it first (apps/kde/Dockerfile.build)" >&2; exit 1; }

remove_container() { docker rm -f "$container" >/dev/null 2>&1 || true; }
trap remove_container EXIT
trap 'exit 130' INT TERM

# tesseract reads the grabs of the window; libkf6runner-dev is for the check with KRunner's own library.
docker build -q -t "$image" - >/dev/null <<DOCKERFILE
FROM $base
USER root
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-eng libkf6runner-dev \
 && rm -rf /var/lib/apt/lists/*
USER builder
HEALTHCHECK --interval=60s --timeout=5s CMD cmake --version >/dev/null || exit 1
DOCKERFILE

for volume in sy-launcher-e2e-target sy-launcher-e2e-cargo sy-launcher-e2e-kde; do docker volume create "$volume" >/dev/null; done

echo "building Core, yard and the helper"
# Same toolchain as scripts/e2e-linux.Dockerfile.
docker run --rm --name "$container" --cpus 4 -v "$root":/work:ro -v sy-launcher-e2e-target:/target \
  -v sy-launcher-e2e-cargo:/usr/local/cargo/registry -w /work -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS=4 rust:1.94-bookworm \
  cargo build -q --locked -p switchyard-core -p yard -p switchyard-launcher

echo "building the KDE app"
docker run --rm --name "$container" --cpus 4 -u root -v sy-launcher-e2e-kde:/build "$image" chown builder:builder /build
docker run --rm --name "$container" --cpus 4 -v "$root":/src:ro -v sy-launcher-e2e-kde:/build "$image" bash -c \
  'cmake -S /src/apps/kde -B /build/main -G Ninja -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=OFF >/dev/null &&
   cmake --build /build/main --parallel 4 --target switchyard > /build/build.log || { tail -40 /build/build.log >&2; exit 1; }'

# Root only to put the files at their real paths; the script then goes on as the user `builder`.
shots=()
if [[ -n "${SY_SHOTS:-}" ]]; then
  mkdir -p "$SY_SHOTS"
  chmod 777 "$SY_SHOTS"
  shots=(-v "$SY_SHOTS":/shots)
fi
docker run --rm --init --name "$container" --cpus 4 -u root -v "$root":/src:ro -v sy-launcher-e2e-kde:/build:ro \
  -v sy-launcher-e2e-target:/target:ro "${shots[@]}" "$image" bash /src/apps/kde/scripts/e2e-launcher-inner.sh
echo "e2e-launcher: all steps passed"
