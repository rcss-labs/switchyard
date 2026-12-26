#!/usr/bin/env bash
# Switchyard's telemetry against a real collector: the one of docs/telemetry/compose.yaml.
# Core of this tree, with a home and data folder of its own in a temporary folder, sends to it
# (crates/core/tests/telemetry_real.rs), and every metric and every panel of the dashboard is
# asked for. Nothing of a Switchyard that is running here is read or changed.
set -euo pipefail
# A failed command inside $(...) stops the script too.
shopt -s inherit_errexit

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Its own for each run, so that two runs never touch each other.
project="${SWITCHYARD_TELEMETRY_PROJECT:-switchyard-telemetry-real-$$}"
# What the tests of telemetry_real are, all of which have to pass.
tests=3

usage() {
  cat <<U
usage: scripts/telemetry-real.sh [--keep] [-h|--help]

Starts the collector of docs/telemetry/compose.yaml as a Docker project of this run's own on
free loopback ports, runs the $tests tests of telemetry_real against it, asks Grafana for a value
above 0 for every panel of the dashboard, and removes the containers and the volume again.

  --keep   leave the collector running and say how to open and remove it
  --help   this text

SWITCHYARD_TELEMETRY_PROJECT names the Docker project; SWITCHYARD_OTLP_PORT,
SWITCHYARD_GRAFANA_PORT and SWITCHYARD_PROMETHEUS_PORT fix the ports.
Needs docker with compose, curl, jq and cargo. It takes a few minutes.

Exit: 0 all passed, 1 a check or the removal failed, 2 bad usage, 3 a tool is missing,
4 a project of this name exists already (it is not touched).
U
}

keep=0
while (($#)); do
  case "$1" in
    --keep) keep=1 ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      echo "telemetry-real: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

for tool in docker curl jq cargo setsid; do
  command -v "$tool" >/dev/null || {
    echo "telemetry-real: $tool is needed" >&2
    exit 3
  }
done
docker compose version >/dev/null || {
  echo "telemetry-real: docker compose is needed" >&2
  exit 3
}

# What carries this project's label and was there before this run belongs to someone else.
theirs="$(docker ps -aq --filter "label=com.docker.compose.project=$project")"
theirs+="$(docker volume ls -q --filter "label=com.docker.compose.project=$project")"
if [[ -n "$theirs" ]]; then
  echo "telemetry-real: the Docker project $project exists already; it is not touched." >&2
  echo "If it is left over from a run with --keep: docker compose -p $project down -v" >&2
  exit 4
fi

work="$(mktemp -d)"
started=0
cleanup() {
  local status=$?
  # A second Ctrl-C must not leave the containers behind.
  trap '' INT TERM
  set +e
  if ((status != 0 && status != 130 && status != 143)); then
    status=1
  fi
  if ((started)); then
    if ((status != 0)); then
      compose logs --tail 40 >&2
    fi
    if ((keep)); then
      echo "telemetry-real: left running. Remove it with: docker compose -p $project down -v"
    else
      # In a session of its own, out of reach of the terminal's Ctrl-C.
      if ! setsid -w "${compose_command[@]}" down -v --timeout 20 >"$work/down.log" 2>&1; then
        cat "$work/down.log" >&2
        echo "telemetry-real: could not remove the project $project" >&2
        ((status != 0)) || status=1
      fi
    fi
  fi
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# 0: Docker picks a free port. Prometheus is published for this test only, never for the owner.
export SWITCHYARD_OTLP_PORT="${SWITCHYARD_OTLP_PORT:-0}"
export SWITCHYARD_GRAFANA_PORT="${SWITCHYARD_GRAFANA_PORT:-0}"
cat >"$work/test.yaml" <<YAML
services:
  collector:
    restart: "no"
    ports:
      - "127.0.0.1:${SWITCHYARD_PROMETHEUS_PORT:-0}:9090"
YAML

compose_command=(docker compose -p "$project"
  -f "$root/docs/telemetry/compose.yaml" -f "$work/test.yaml")
compose() {
  "${compose_command[@]}" "$@"
}

started=1
compose up -d --wait --wait-timeout 300

address() {
  local at
  at="$(compose port collector "$1")"
  if [[ ! "$at" =~ ^127\.0\.0\.1:[1-9][0-9]*$ ]]; then
    echo "telemetry-real: no loopback port for $1: '$at'" >&2
    return 1
  fi
  echo "http://$at"
}
otlp="$(address 4318)"
grafana="$(address 3000)"
prometheus="$(address 9090)"
echo "telemetry-real: OTLP $otlp, Grafana $grafana, Prometheus $prometheus"

# Without the owner's environment, which may say that a tool sends its own telemetry.
environment=("HOME=$HOME" "PATH=$PATH" "XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-$work}")
for name in CARGO_HOME RUSTUP_HOME CARGO_TARGET_DIR CARGO_BUILD_JOBS; do
  if [[ -n "${!name:-}" ]]; then
    environment+=("$name=${!name}")
  fi
done
(
  cd "$root"
  env -i "${environment[@]}" \
    "SWITCHYARD_TEST_OTLP=$otlp" "SWITCHYARD_TEST_PROMETHEUS=$prometheus" \
    cargo test --locked -p switchyard-core --test telemetry_real -- --ignored --nocapture
) 2>&1 | tee "$work/test.log"
# A run in which a test was left out is no pass.
if ! grep -q "^test result: ok\. $tests passed; 0 failed" "$work/test.log"; then
  echo "FAIL: cargo did not report $tests passed tests" >&2
  exit 1
fi

# The same panels through Grafana, which is what the owner looks at.
provisioned="$(curl -sSf "$grafana/api/dashboards/uid/switchyard" | jq -r .meta.provisioned)"
if [[ "$provisioned" != true ]]; then
  echo "FAIL: Grafana did not load the dashboard of the file" >&2
  exit 1
fi

# A query without data is answered 200 with no fields, so the values are looked at. Without the
# Prometheus flag increase() answers 0, so a row is not enough: one value has to be above 0.
# The panels of the folded rows are among them; the tests switched the names on.
jq -r '.panels[] | ., (.panels // [])[] | .title as $title | (.targets // [])[] | [$title, (.expr
    | gsub("\\$__rate_interval"; "4m") | gsub("\\$__range"; "15m") | gsub("\\$agent"; ".*"))]
    | @tsv' "$root/docs/telemetry/grafana-dashboard.json" >"$work/queries"
failed=0
panels=0
while IFS=$'\t' read -r title query; do
  panels=$((panels + 1))
  above="$(jq -n --arg expr "$query" '{from: "now-15m", to: "now", queries: [{refId: "A",
      datasource: {uid: "prometheus"}, expr: $expr, instant: true}]}' |
    curl -sSf -H 'Content-Type: application/json' --data-binary @- "$grafana/api/ds/query" |
    jq '[.results.A.frames[]? | select((.schema.fields | length) > 0) | .data.values[1][]?
        | select(type == "number" and . > 0)] | length')"
  if [[ "$above" == 0 ]]; then
    echo "FAIL: panel \"$title\" has no value above 0: $query" >&2
    failed=1
  fi
done <"$work/queries"
if ((failed || panels == 0)); then
  exit 1
fi
echo "PASS: Grafana gave a value above 0 for each of $panels panel queries"
if ((keep)); then
  echo "telemetry-real: the dashboard is at $grafana/d/switchyard"
fi
