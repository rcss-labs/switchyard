#!/usr/bin/env bash
# A real Yumdrake to test Switchyard against: its demo, which runs real deployment steps in
# Floci, a local AWS emulator. Nothing real is read or changed: every account, password and
# token is made here and dies with the containers, and no AWS account is reached.
#
# Every `scenario_*` function prints PASS or FAIL lines. The server, the tokens and the run
# numbers are left in the variables set by `make_identities` and `scenario_*`.
set -euo pipefail
# A failed request inside $(...) stops the script too.
shopt -s inherit_errexit

# The Yumdrake that was tested. Raise it on purpose, not by following a branch.
commit=fd9a6ffec487ec05130b6a529d27bae8bd5f5a53
repo=https://github.com/rcss-labs/yumdrake
go_image=golang:1.27.4

# Names of its own, so that a demo the owner runs (`make demo`) is never touched.
project=switchyard-yumdrake
network="${project}_default"
registry_name=floci-aws-switchyard-yumdrake-ecr-registry

usage() {
  cat <<U
usage: scripts/yumdrake-real.sh [-h|--help]

Starts Yumdrake (commit ${commit:0:12}) with its demo on Floci, on loopback only, builds its CLI,
makes two users, a service user and a token for each, and checks:
  - a deploy whose container crashes really fails, and the owner's limited, read-only token
    lists it apart from another user's by who asked for it
  - an agent's CLI, with the service user's token, reads the log of that run
  - the same token is refused to start a run (exit 6)
  - a later deploy of a good version succeeds

Everything it starts is removed at the end. The built images and the checkout are kept, so a
second run is much faster. Needs Docker with Compose 2.24 or newer, git, curl and jq. The
first run downloads a few GB and takes several minutes.

Environment:
  YUMDRAKE_REAL_CACHE       the checkout and the CLI (default: \${XDG_CACHE_HOME:-~/.cache}/switchyard/yumdrake)
  YUMDRAKE_REAL_PORT        Yumdrake's port (default: the first free one from 18680)
  YUMDRAKE_REAL_FLOCI_PORT  Floci's port (default: the first free one from 18766)

Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here.
U
}

case "${1:-}" in
  '') ;;
  -h|--help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }

cache="${YUMDRAKE_REAL_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/switchyard/yumdrake}"
src="$cache/src"
work=""
started=0
failures=0
volumes_before=""
networks_before=""

say() { echo "yumdrake-real: $1"; }
pass() { say "PASS: $1"; }
fail() { say "FAIL: $1" >&2; failures=$((failures + 1)); }
die() { say "$1" >&2; exit "${2:-1}"; }
# A check that nothing later can do without.
abort() {
  fail "$1"
  if [[ $started -eq 1 ]]; then
    compose ps >&2 || true
    compose logs --tail 20 >&2 || true
  fi
  exit 1
}

# The caller's own YUMDRAKE_* and AWS_* variables would win over the demo's settings.
compose() {
  local unset_args=() name
  while IFS= read -r name; do unset_args+=(-u "$name"); done < <(compgen -e | grep -E '^(YUMDRAKE_|AWS_|COMPOSE_)' || true)
  env ${unset_args[@]+"${unset_args[@]}"} VERSION="${commit:0:12}" COMMIT="${commit:0:12}" \
    docker compose -p "$project" --project-directory "$src/deploy/compose" --env-file "$work/demo.env" \
    -f "$src/deploy/compose/compose.yaml" -f "$src/deploy/compose/compose.demo.yaml" "$@"
}

# What Floci made besides containers, and was not there before this run.
remove_new() { # kind, names before
  local name
  while IFS= read -r name; do
    [[ -n $name ]] || continue
    grep -qxF -- "$name" <<<"$2" && continue
    docker "$1" rm "$name" >/dev/null 2>&1 || true # still in use by another Floci: kept
  done < <(docker "$1" ls --format '{{.Name}}' | grep '^floci-' || true)
}

# The task images the daemon pulled from this Floci, on its port. Removing a tag can leave the
# image behind under its digest, so it looks again.
remove_pulled_images() {
  local _
  for _ in 1 2 3; do
    docker images --digests --format '{{.Repository}} {{.Tag}} {{.Digest}}' |
      awk -v from="localhost:$floci_port/" 'index($1, from) == 1 { print ($2 == "<none>" ? $1 "@" $3 : $1 ":" $2) }' |
      xargs -r docker rmi >/dev/null 2>&1 || true
  done
}

cleanup() {
  local status=$?
  trap - EXIT INT TERM
  if [[ $started -eq 1 ]]; then
    say "removing what was started"
    # Floci first: while it runs it starts containers of its own, which are not Compose's.
    compose stop -t 5 floci >/dev/null 2>&1 || true
    "$src/scripts/floci-clean.sh" --network "$network" >/dev/null 2>&1 || true
    docker rm -f -v "$registry_name" >/dev/null 2>&1 || true
    compose down -v --remove-orphans >/dev/null 2>&1 || true
    remove_new volume "$volumes_before"
    remove_new network "$networks_before"
    remove_pulled_images
    local left
    left="$({ docker ps -aq --filter "label=com.docker.compose.project=$project"
              docker ps -aq --filter "network=$network"
              docker ps -aq --filter "name=^${registry_name}\$"; } | sort -u | grep -c . || true)"
    if [[ $left -eq 0 ]]; then pass "no container of this run is left"; else fail "$left container(s) of this run are left"; fi
  fi
  [[ -n $work ]] && rm -rf "$work"
  [[ $status -ne 0 && $status -ne 3 && $status -ne 130 ]] && status=1
  [[ $failures -gt 0 && $status -eq 0 ]] && status=1
  if [[ $status -eq 0 ]]; then say "all checks passed"; else say "failed (exit $status)" >&2; fi
  exit "$status"
}

require_tools() {
  local tool
  for tool in docker git curl jq; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
  docker info >/dev/null 2>&1 || die "Docker is not available" 3
  docker compose version >/dev/null 2>&1 || die "Docker Compose is required" 3
  [[ -z "$(docker ps -aq --filter "label=com.docker.compose.project=$project")" ]] ||
    die "containers of project $project exist already (another run?); remove them first" 3
}

checkout() {
  if [[ ! -d $src/.git ]]; then
    git init -q "$src"
    git -C "$src" remote add origin "$repo"
  fi
  if ! git -C "$src" cat-file -e "$commit^{commit}" 2>/dev/null; then
    say "fetching Yumdrake ${commit:0:12}"
    git -C "$src" fetch -q --depth 1 origin "$commit"
  fi
  git -C "$src" checkout -q --detach --force "$commit"
}

port_taken() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }
free_port() {
  local port="$1"
  while port_taken "$port"; do port=$((port + 1)); done
  echo "$port"
}

start_yumdrake() {
  local http_port="${YUMDRAKE_REAL_PORT:-$(free_port 18680)}"
  floci_port="${YUMDRAKE_REAL_FLOCI_PORT:-$(free_port 18766)}"
  port_taken "$http_port" && die "port $http_port is in use" 3
  port_taken "$floci_port" && die "port $floci_port is in use" 3
  server="http://localhost:$http_port"

  local images="switchyard-yumdrake" tag="${commit:0:12}"
  # The demo's settings are public and committed by Yumdrake; only ports and names are ours.
  grep -vE '^(YUMDRAKE_HTTP_PORT|YUMDRAKE_PUBLIC_URL|YUMDRAKE_IMAGE_REPO|YUMDRAKE_VERSION|YUMDRAKE_DEMO_FLOCI_PORT)=' \
    "$src/deploy/compose/demo/demo.env" >"$work/demo.env"
  cat >>"$work/demo.env" <<E
YUMDRAKE_IMAGE_REPO=$images
YUMDRAKE_VERSION=$tag
YUMDRAKE_HTTP_PORT=$http_port
YUMDRAKE_PUBLIC_URL=$server
YUMDRAKE_DEMO_FLOCI_PORT=$floci_port
YUMDRAKE_DEMO_REGISTRY_NAME=$registry_name
YUMDRAKE_DEMO_REGISTRY_PORT_FROM=$(free_port 5500)
YUMDRAKE_DEMO_REGISTRY_PORT_TO=5599
E

  local build=--no-build name
  for name in orchestrator runner demo assistant; do
    docker image inspect "$images/yumdrake-$name:$tag" >/dev/null 2>&1 || build=--build
  done
  volumes_before="$(docker volume ls --format '{{.Name}}')"
  networks_before="$(docker network ls --format '{{.Name}}')"
  started=1
  say "starting Yumdrake on $server ($([[ $build == --build ]] && echo building the images || echo images reused))"
  compose up -d "$build" --wait --wait-timeout 900 >"$work/up.log" 2>&1 || { tail -n 40 "$work/up.log" >&2; abort "the demo did not become healthy"; }
  # `up --wait` can return between two attempts of the seeding helper.
  local health="" _
  for _ in $(seq 1 180); do
    health="$(docker inspect -f '{{.State.Health.Status}}' "$(compose ps -q demo)" 2>/dev/null || true)"
    [[ $health == healthy ]] && break
    sleep 5
  done
  [[ $health == healthy ]] || abort "the demo never finished seeding"
  pass "Yumdrake answers on $server, seeded on Floci"
}

build_cli() {
  cli="$cache/bin/yumdrake-${commit:0:12}"
  if [[ ! -x $cli ]]; then
    say "building the yumdrake CLI"
    mkdir -p "$cache/bin" "$work/cli"
    # In a container: the Go this module asks for need not be installed here.
    docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp -e CGO_ENABLED=0 \
      -e GOOS="$(uname -s | tr '[:upper:]' '[:lower:]')" -e GOARCH="$(uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')" \
      -v "$src/cli:/src:ro" -v "$work/cli:/out" -w /src "$go_image" \
      go build -buildvcs=false -o /out/yumdrake ./cmd/yumdrake || abort "the CLI did not build"
    mv "$work/cli/yumdrake" "$cli"
  fi
  "$cli" version >/dev/null || abort "the CLI does not run here"
  pass "the CLI is built"
}

# ---- the API -----------------------------------------------------------------

# api WHO METHOD PATH [BODY]: WHO is a browser session (admin, a, b) or a token (inbox, agent).
api() {
  local who="$1" method="$2" path="$3" auth=()
  case "$who" in
    inbox|agent) auth=(-H "@$work/$who.header") ;;
    *) auth=(-b "$work/$who.jar" -H "Origin: $server") ;;
  esac
  local out status
  out="$(curl -sS --max-time 60 -w '\n%{http_code}' -X "$method" "${auth[@]}" \
    ${4:+-H 'Content-Type: application/json' --data-binary "$4"} "$server$path")" || return 1
  status="${out##*$'\n'}" out="${out%$'\n'*}"
  if [[ $status != 2?? ]]; then
    say "$method $path as $who answered $status: $(jq -r '.error.message // empty' <<<"$out" 2>/dev/null)" >&2
    return 1
  fi
  printf '%s\n' "$out"
}

sign_in() { # who, email, password
  jq -n --arg e "$2" --arg p "$3" '{email:$e,password:$p}' |
    curl -fsS --max-time 30 -o /dev/null -c "$work/$1.jar" -H "Origin: $server" -H 'Content-Type: application/json' \
      --data-binary @- "$server/api/v1/auth/login" || abort "$2 could not sign in"
}

group_id() {
  api admin GET /api/v1/admin/groups | jq -re --arg n "$1" '.groups[] | select(.name == $n) | .id'
}

# Yumdrake asks a password of a service user too, though it cannot sign in with it.
make_user() { # email, name, kind, group, password: prints the id
  local group id
  group="$(group_id "$4")"
  id="$(api admin POST /api/v1/admin/users "$(jq -n --arg e "$1" --arg n "$2" --arg s "$3" --arg p "$5" \
    '{email:$e,name:$n,source:$s,password:$p}')" | jq -re .id)"
  api admin PATCH "/api/v1/admin/users/$id" "{\"group_ids\":[$group]}" >/dev/null
  echo "$id"
}

# Limited and read-only, with view_logs: what both of Switchyard's cards ask for.
token_body() {
  jq -nc --arg n "$1" '{name:$n,ttl_days:1,access:"limited",read_only:true,grants:[{action:"view_logs"}]}'
}

keep_token() { # who, the answer that holds the plaintext
  local plaintext
  plaintext="$(jq -re .plaintext <<<"$2")" || abort "no token was made"
  printf 'Authorization: Bearer %s\n' "$plaintext" >"$work/$1.header"
}
token_of() { sed 's/^Authorization: Bearer //' "$work/$1.header"; }

# Sets user_a_id, user_b_id, service_id and the tokens `inbox` (user A's) and `agent` (the service user's).
make_identities() {
  # The demo's admin and its password are public, printed in Yumdrake's README.
  sign_in admin admin@demo.yumdrake.test demo-admin-password
  local password
  password="$(od -An -N18 -tx1 /dev/urandom | tr -d ' \n')"
  user_a_id="$(make_user owner@switchyard.test 'Switchyard Owner' local Deployers "$password")"
  user_b_id="$(make_user other@switchyard.test 'Somebody Else' local Deployers "$password")"
  service_id="$(make_user agents@switchyard.test 'Switchyard Agents' service Viewers "$password")"
  sign_in a owner@switchyard.test "$password"
  sign_in b other@switchyard.test "$password"
  keep_token inbox "$(api a POST /api/v1/tokens "$(token_body switchyard-inbox)")"
  keep_token agent "$(api admin POST "/api/v1/admin/users/$service_id/tokens" "$(token_body switchyard-agents)")"
  [[ "$(api inbox GET /api/v1/me | jq -r .id)" == "$user_a_id" && "$(api agent GET /api/v1/me | jq -r .id)" == "$service_id" ]] ||
    abort "the tokens do not answer as their users"
  pass "two users, a service user and a limited, read-only token for the owner and for agents"
}

# ---- runs --------------------------------------------------------------------

deploy_api() { # session, environment, version: prints the run number
  api "$1" POST "/api/v1/jobs/$job/runs" "{\"environment\":\"$2\",\"selection\":{\"api\":{\"version\":\"$3\",\"services\":{\"api\":\"\"}}},\"start\":true}" |
    jq -re .id
}

# Prints the final state of a run, or the one it is in after 7 minutes.
final_state() {
  local state="" deadline=$((SECONDS + 420))
  while [[ $SECONDS -lt $deadline ]]; do
    state="$(api inbox GET "/api/v1/runs/$1" | jq -r .state)" || state=""
    case "$state" in
      succeeded|partially_succeeded|failed|cancelled|rejected|expired|invalidated|needs_reconciliation) break ;;
    esac
    sleep 3
  done
  echo "$state"
}

expect_state() { # run, wanted (one state, or several with |), what
  local state
  state="$(final_state "$1")"
  if [[ "|$2|" == *"|$state|"* && -n $state ]]; then pass "$3: run $1 is $state"; else abort "$3: run $1 is '$state', want $2"; fi
}

# The query of the Inbox.
failed_runs() {
  api inbox GET '/api/v1/runs?state=failed&state=partially_succeeded&state=needs_reconciliation&since=7d&limit=100'
}

# Sets job, run_a (the owner's, dev) and run_b (the other user's, qa), both failed.
scenario_failed_runs() {
  job="$(api a GET /api/v1/jobs | jq -re '.jobs[] | select(.job_id == "deploy-api") | .id')" || abort "the demo has no job deploy-api"
  # The demo's api 1.4.3 exits at once.
  run_a="$(deploy_api a dev 1.4.3)" || abort "the owner could not start a run"
  run_b="$(deploy_api b qa 1.4.3)" || abort "the other user could not start a run"
  # Partly succeeded, not failed: the config was copied before the container crashed. Both are
  # failures to the Inbox.
  expect_state "$run_a" 'failed|partially_succeeded' "the owner's deploy of a crashing image"
  expect_state "$run_b" 'failed|partially_succeeded' "the other user's deploy of it"
  if failed_runs | jq -e --argjson a "$run_a" --argjson b "$run_b" --argjson me "$user_a_id" --argjson other "$user_b_id" \
      '([.runs[] | select(.requested_by == $me) | .id] == [$a]) and ([.runs[] | select(.requested_by == $other) | .id] == [$b])' >/dev/null; then
    pass "the owner's token lists both failed runs, and requested_by tells them apart"
  else
    fail "the failed runs of the two users are not told apart by requested_by"
  fi
  if api inbox GET "/api/v1/runs/$run_a/handoff" | jq -e '.prompt | length > 0' >/dev/null; then
    pass "the owner's token gets the handoff of the failed run"
  else
    fail "no handoff of the failed run"
  fi
}

# yumdrake as an agent has it: nothing of the caller's, only the two variables.
agent_cli() {
  env -i PATH="$PATH" HOME="$work/agent-home" NO_COLOR=1 YUMDRAKE_SERVER="$server" YUMDRAKE_TOKEN="$(token_of agent)" "$cli" "$@"
}

scenario_agent_cli() {
  mkdir -p "$work/agent-home"
  if agent_cli runs log "$run_a" -o json >"$work/log.json" && jq -e '[.lines[].text | select(test("exit"; "i"))] | length > 0' "$work/log.json" >/dev/null; then
    pass "yumdrake runs log $run_a -o json gives the agent the log"
  else
    fail "the agent's CLI did not read the log of run $run_a"
  fi
  local before after code=0
  before="$(api inbox GET '/api/v1/runs?limit=100' | jq '.runs | length')"
  agent_cli run deploy-api --env dev --set api=1.4.2 --yes >"$work/refused.out" 2>&1 || code=$?
  after="$(api inbox GET '/api/v1/runs?limit=100' | jq '.runs | length')"
  if [[ $code -eq 6 && $before == "$after" ]]; then
    pass "yumdrake run with the read-only token exits 6 and starts nothing"
  else
    fail "yumdrake run with the read-only token: exit $code (want 6), $before runs before and $after after: $(tail -n 3 "$work/refused.out")"
  fi
}

# Sets run_later, which covers run_a.
scenario_later_success() {
  run_later="$(deploy_api a dev 1.4.2)" || abort "the owner could not start the later run"
  expect_state "$run_later" succeeded "a later deploy of a good version"
}

main() {
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM
  # Containers read files of the checkout as other users. What is secret is in $work, which mktemp makes private.
  umask 022
  mkdir -p "$cache"
  work="$(mktemp -d)"
  checkout
  start_yumdrake
  build_cli
  make_identities
  scenario_failed_runs
  scenario_agent_cli
  scenario_later_success
}

main
