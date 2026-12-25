#!/usr/bin/env bash
# Switchyard against a real Yumdrake: its demo, which runs real deployment steps in
# Floci, a local AWS emulator. Nothing real is read or changed: every account, password and
# token is made here and dies with the containers, and no AWS account is reached.
#
# Switchyard is a Core of this tree with a home, data folder, socket and secret store of its own,
# all in a temporary folder. Nothing of a Switchyard that is running here is read or changed.
# Every `scenario_*` function prints PASS or FAIL lines.
set -euo pipefail
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404)); then
  echo "yumdrake-real: bash 4.4 or newer is needed (macOS ships 3.2: brew install bash)" >&2
  exit 3
fi
# A failed request inside $(...) stops the script too.
shopt -s inherit_errexit

# The Yumdrake that was tested. Raise it on purpose, not by following a branch.
commit=fd9a6ffec487ec05130b6a529d27bae8bd5f5a53
repo=https://github.com/rcss-labs/yumdrake
go_image=golang:1.27.4

# Names of its own, so that a demo the owner runs (`make demo`) is never touched.
project=switchyard-yumdrake
network="${project}_default"
registry_name="floci-aws-switchyard-yumdrake-ecr-registry"
# One run at a time on this computer: they would share the names above. Not in the cache, which
# may differ between two runs.
lock=/tmp/switchyard-yumdrake.lock

# A caller's Git variables would turn the checkout below on another repository.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

usage() {
  cat <<U
usage: scripts/yumdrake-real.sh [-h|--help]

Starts Yumdrake (commit ${commit:0:12}) with its demo on Floci, on loopback only, builds its CLI
and Switchyard's Core, makes two users, a service user and a token for each, connects the Core
with both tokens, and checks:
  - a deploy whose container crashes really fails, and the owner's run is in the Inbox while
    another user's is not
  - the brief of an agent on it holds Yumdrake's handoff
  - that agent's yumdrake is signed in as the agents' user, with its token and not the owner's,
    reads the log of the run, and is refused to start a run (exit 6)
  - a later deploy of a good version takes the item out of the Inbox

What can be told to be this run's is removed at the end; what Floci names the same for every
run (its registry's data volume) stays and is listed, also on a computer that had none: that is
on purpose. The base images that were pulled stay too, and the built images and the checkout are
kept, so a second run is much faster. Only one run at a time
($lock).

Needs Linux (elsewhere Core would use the owner's key store), Docker with Compose 2.24 or
newer, git, curl, jq, python3 and cargo. The first run downloads a few GB and takes several
minutes.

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
locked=0
failures=0
networks_before=""
images_before=""
core_pid=""
terminal_pid=""
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# A reader that went away (`| tee` and Ctrl-C) must not stop the cleanup at its first line.
say() { echo "yumdrake-real: $1" || true; }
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

list_images() {
  docker images --digests --format '{{.Repository}} {{.Tag}} {{.Digest}}'
}

# The demo's task images, which the daemon pulled from this Floci, on its port. Those that were
# there before this run stay. Removing a tag can leave the image behind under its digest, so it
# looks again.
remove_pulled_images() {
  local _
  for _ in 1 2 3; do
    awk -v from="localhost:$floci_port/" '
        NR == FNR { if ($2 != "<none>") tag[$1 ":" $2] = 1; if ($3 != "<none>") digest[$1 "@" $3] = 1; next }
        index($1, from) != 1 || $1 !~ /\/yd-[^\/]*-demo-[^\/]*$/ { next }
        ($1 ":" $2) in tag || ($1 "@" $3) in digest { next }
        { print ($2 == "<none>" ? $1 "@" $3 : $1 ":" $2) }' \
      <(printf '%s\n' "$images_before") <(list_images) |
      xargs -r docker rmi >/dev/null 2>&1 || true
  done
}

# Removes what is this run's: by the Compose project, by the names given to it, and the VPC
# networks its own Floci is on. Fails when a container is left or that cannot be told.
remove_run() {
  local floci vpcs="" net
  floci="$(compose ps -aq floci 2>/dev/null || true)"
  if [[ -n $floci ]]; then
    vpcs="$(docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{println $name}}{{end}}' "$floci" 2>/dev/null |
      grep '^floci-aws-vpc-' || true)"
  fi
  # Floci first: while it runs it starts containers of its own, which are not Compose's.
  compose stop -t 5 floci >/dev/null 2>&1 || true
  "$src/scripts/floci-clean.sh" --network "$network" >/dev/null 2>&1 || true
  docker rm -f -v "$registry_name" >/dev/null 2>&1 || true
  compose down -v --remove-orphans >/dev/null 2>&1 || true
  while IFS= read -r net; do
    [[ -n $net ]] || continue
    grep -qxF -- "$net" <<<"$networks_before" && continue
    docker network rm "$net" >/dev/null 2>&1 || true # refused while another container is on it
  done <<<"$vpcs"
  remove_pulled_images

  local shared
  shared="$({ docker volume ls --format 'volume {{.Name}}'; docker network ls --format 'network {{.Name}}'; } |
    grep ' floci-' || true)"
  if [[ -n $shared ]]; then
    say "left in place, as they cannot be told to be this run's:"
    while IFS= read -r net; do say "  $net"; done <<<"$shared"
  fi

  local by_project by_network by_name left
  if ! by_project="$(docker ps -aq --filter "label=com.docker.compose.project=$project")" ||
    ! by_network="$(docker ps -aq --filter "network=$network")" ||
    ! by_name="$(docker ps -aq --filter "name=^${registry_name}\$")"; then
    fail "Docker did not say whether containers of this run are left"
    return 1
  fi
  left="$(printf '%s\n' "$by_project" "$by_network" "$by_name" | sort -u | grep -c . || true)"
  if [[ $left -ne 0 ]]; then
    fail "$left container(s) of this run are left"
    return 1
  fi
  pass "no container of this run is left"
}

cleanup() {
  local status=$?
  trap - EXIT
  # A second Ctrl-C, or a reader that is gone, must not leave half of it behind.
  trap '' INT TERM HUP PIPE
  stop_core
  if [[ $started -eq 1 ]]; then
    say "removing what was started"
    # In a process group of its own, so that a Ctrl-C at the terminal does not reach docker.
    set -m
    remove_run </dev/null &
    wait "$!" || failures=$((failures + 1))
    set +m
  fi
  if [[ -n $work ]] && ! rm -rf "$work"; then
    fail "$work could not be removed"
  fi
  if [[ $locked -eq 1 ]]; then
    rm -f "$lock/pid"
    rmdir "$lock" || true
  fi
  [[ $status -ne 0 && $status -ne 3 && $status -ne 130 ]] && status=1
  [[ $failures -gt 0 && $status -eq 0 ]] && status=1
  if [[ $status -eq 0 ]]; then say "all checks passed"; else say "failed (exit $status)" >&2; fi
  exit "$status"
}

require_tools() {
  local tool
  [[ "$(uname -s)" == Linux ]] || die "needs Linux: elsewhere Core would use the owner's key store" 3
  for tool in docker git curl jq python3 cargo sha256sum; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
  docker info >/dev/null 2>&1 || die "Docker is not available" 3
  docker compose version >/dev/null 2>&1 || die "Docker Compose is required" 3
}

take_lock() {
  if ! mkdir "$lock" 2>/dev/null; then
    die "another run (pid $(cat "$lock/pid" 2>/dev/null || echo unknown)) holds $lock; if none is running, remove that directory" 3
  fi
  locked=1
  echo "$$" >"$lock/pid"
}

# What an earlier run, stopped too hard to clean up, may have left.
refuse_leftovers() {
  local filter="label=com.docker.compose.project=$project" containers registry volumes networks
  containers="$(docker ps -aq --filter "$filter")"
  registry="$(docker ps -aq --filter "name=^${registry_name}\$")"
  volumes="$(docker volume ls -q --filter "$filter")"
  networks="$(docker network ls -q --filter "$filter")"
  [[ -z $containers$registry$volumes$networks ]] ||
    die "containers, volumes or networks of project $project (or $registry_name) exist already; remove them first" 3
}

# `checkout --force` throws changes away, so only in a directory this script made.
checkout() {
  local marker="$src/.switchyard-yumdrake"
  if [[ -e $src || -L $src ]]; then
    [[ -f $marker ]] || die "$src was not made by this script; move it away or set YUMDRAKE_REAL_CACHE" 3
  else
    mkdir -p "$src"
    : >"$marker"
  fi
  [[ -d $src/.git ]] || git init -q "$src"
  if ! git -C "$src" cat-file -e "$commit^{commit}" 2>/dev/null; then
    say "fetching Yumdrake ${commit:0:12}"
    git -C "$src" fetch -q --depth 1 "$repo" "$commit"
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
  networks_before="$(docker network ls --format '{{.Name}}')"
  images_before="$(list_images)"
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
  # The body goes on stdin: it may hold a password, and arguments are there for all to see.
  local out status data=()
  [[ -z ${4:-} ]] || data=(-H 'Content-Type: application/json' --data-binary @-)
  out="$(curl -sS --max-time 60 -w '\n%{http_code}' -X "$method" "${auth[@]}" "${data[@]}" "$server$path" <<<"${4:-}")" ||
    return 1
  status="${out##*$'\n'}" out="${out%$'\n'*}"
  if [[ $status != 2?? ]]; then
    say "$method $path as $who answered $status: $(jq -r '.error.message // empty' <<<"$out" 2>/dev/null)" >&2
    return 1
  fi
  printf '%s\n' "$out"
}

sign_in() { # who, email, password
  E="$2" P="$3" jq -n '{email:$ENV.E,password:$ENV.P}' |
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
  id="$(api admin POST /api/v1/admin/users "$(P="$5" jq -n --arg e "$1" --arg n "$2" --arg s "$3" \
    '{email:$e,name:$n,source:$s,password:$ENV.P}')" | jq -re .id)"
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
  token_is inbox "$user_a_id" || abort "the owner's token is not a limited, read-only token of the owner"
  token_is agent "$service_id" || abort "the agents' token is not a limited, read-only token of the service user"
  pass "two users, a service user and a limited, read-only token for the owner and for agents"
}

token_is() { # who, the user's id
  api "$1" GET /api/v1/me |
    jq -e --argjson id "$2" '.id == $id and .token.access == "limited" and .token.read_only == true' >/dev/null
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
  if [[ "|$2|" == *"|$state|"* && -n $state ]]; then
    pass "$3: run $1 is $state"
    return
  fi
  api inbox GET "/api/v1/runs/$1" | jq -r '.summary.failures[] | "\(.step) \(.service): \(.short): \(.detail)"' >&2 || true
  abort "$3: run $1 is '$state', want $2"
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
  # Partly succeeded, not failed: the config was copied before the container crashed. Both are
  # failures to the Inbox.
  expect_state "$run_a" 'failed|partially_succeeded' "the owner's deploy of a crashing image"
  # One after the other: dev and qa of the demo share the task definition family `api`, and two
  # deploys at once can leave dev on the revision of qa, on which no later deploy of dev works.
  run_b="$(deploy_api b qa 1.4.3)" || abort "the other user could not start a run"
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

# ---- Switchyard --------------------------------------------------------------

# Built with nothing of the caller's environment but what cargo needs.
build_core() {
  say "building Switchyard's Core"
  local keep=(HOME="$HOME" PATH="$PATH" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-5}") name
  for name in CARGO_HOME RUSTUP_HOME CARGO_TARGET_DIR; do
    [[ -z ${!name:-} ]] || keep+=("$name=${!name}")
  done
  (cd "$root" && env -i "${keep[@]}" cargo build -q -p switchyard-core -p yard) || abort "Core did not build"
  local target="${CARGO_TARGET_DIR:-$root/target}"
  core_bin="$target/debug/switchyard-core" yard_bin="$target/debug/yard"
}

# A key store, and the two programs Core asks about it, that keep everything in $work.
write_secret_store() {
  mkdir -p "$work/secrets"
  cat >"$work/bin/secret-tool" <<E
#!/usr/bin/env bash
entry="$work/secrets/\${*: -3:1}.\${*: -1}"
case "\$1" in
  store) cat >"\$entry" ;;
  lookup) [[ -f \$entry ]] && cat "\$entry" ;;
  clear) rm -f "\$entry" ;;
  *) exit 2 ;;
esac
E
  printf '#!/bin/sh\necho "b false"\n' >"$work/bin/busctl"
  printf '#!/bin/sh\nexit 1\n' >"$work/bin/kwallet-query"
}

# A stand-in for `claude`: it does with its own environment what an agent is asked to do, and
# writes down what happened. No value of a variable is written, only its hash.
write_fake_agent() {
  cat >"$work/bin/fake-agent" <<E
#!/usr/bin/env bash
case " \$* " in
  *' --settings '*) ;;
  *) echo '2.1.300 (Claude Code)'; exit 0 ;;
esac
out="$work/agent"
run="\$(cat "\$out/run")"
hash() { printf '%s' "\$1" | sha256sum | cut -d' ' -f1; }
for name in \$(compgen -e); do hash "\${!name}"; done >"\$out/env.sha"
hash "\${YUMDRAKE_TOKEN:-}" >"\$out/token.sha"
printf '%s\n' "\${YUMDRAKE_SERVER:-}" >"\$out/server"
code=0; yumdrake whoami >"\$out/whoami" 2>&1 || code=\$?
echo "\$code" >"\$out/whoami.code"
code=0; yumdrake runs log "\$run" -o json >"\$out/log.json" 2>"\$out/log.err" || code=\$?
echo "\$code" >"\$out/log.code"
code=0; yumdrake run deploy-api --env dev --set api=1.4.2 --yes >"\$out/run.out" 2>&1 || code=\$?
echo "\$code" >"\$out/run.code"
: >"\$out/done"
exec cat >/dev/null
E
}

start_core() {
  local dir
  for dir in bin home data run agents agent; do mkdir -p "$work/$dir"; done
  write_secret_store
  write_fake_agent
  chmod 700 "$work/run" "$work/bin/"*
  ln -s "$cli" "$work/bin/yumdrake"
  # The login shell that Core asks for the agents' PATH reads this.
  # shellcheck disable=SC2016 # $PATH is for the shell that reads the file.
  printf 'export PATH="%s:$PATH"\n' "$work/bin" >"$work/home/.profile"
  printf '[user]\n\tname = e2e\n\temail = e2e@example.invalid\n[init]\n\tdefaultBranch = main\n' >"$work/home/.gitconfig"
  core_socket="$work/run/core.sock"
  # Nothing of the caller's: no token, no AWS key, no session bus. The dead DOCKER_HOST does
  # not take Docker away, as Core then turns to /var/run/docker.sock; nothing here asks it to.
  core_env=(env -i HOME="$work/home" USER=e2e SHELL=/bin/bash PATH="$work/bin:/usr/bin:/bin" TERM=xterm-256color
    XDG_RUNTIME_DIR="$work/run" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent DOCKER_HOST=unix:///nonexistent
    SWITCHYARD_SOCKET="$core_socket" SWITCHYARD_DATA_DIR="$work/data" SWITCHYARD_AGENT_SOCKET_DIR="$work/agents"
    SWITCHYARD_SECRET_STORE=secret-service SWITCHYARD_CLAUDE="$work/bin/fake-agent" SWITCHYARD_CODEX=/bin/false)
  "${core_env[@]}" "$core_bin" >"$work/core.log" 2>&1 </dev/null &
  core_pid=$!
  local _
  for _ in $(seq 1 100); do
    [[ -S $core_socket ]] && break
    kill -0 "$core_pid" 2>/dev/null || break
    sleep 0.1
  done
  if [[ ! -S $core_socket ]]; then
    tail -n 20 "$work/core.log" >&2
    abort "Core did not start"
  fi
  # A look of Core's own after the later run has succeeded would settle the item before
  # scenario_settled has seen it. Core reads this before its first wait, 5 s after its start.
  rpc settings.save <<<'{"settings":{"poll_interval_seconds":3600}}' >/dev/null || abort "Core's poll interval was not set"
}

stop_core() {
  local pid _
  for pid in $terminal_pid $core_pid; do
    kill "$pid" 2>/dev/null || continue
    for _ in $(seq 1 50); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  done
  terminal_pid="" core_pid=""
}

# rpc METHOD, parameters on stdin (none: </dev/null): prints the result. A token is in them, so
# they are never arguments.
rpc() {
  python3 -I -c '
import json, socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(60)
s.connect(sys.argv[1])
params = json.loads(sys.stdin.read().strip() or "null")
s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[2], "params": params}) + "\n").encode())
answer = json.loads(s.makefile("rb").readline())
if "error" in answer:
    sys.exit("rpc " + sys.argv[2] + ": " + answer["error"].get("message", ""))
print(json.dumps(answer["result"]))
' "$core_socket" "$1"
}

connect() { # the connector, the token it gets
  local answer
  answer="$(N="$1" S="$server" T="$(token_of "$2")" jq -n '{name:$ENV.N,site:$ENV.S,token:$ENV.T}' | rpc connectors.connect)" ||
    abort "$1 was not connected"
  jq -e '.state == "connected"' <<<"$answer" >/dev/null || abort "$1 is $(jq -r .state <<<"$answer")"
}

scenario_connect() {
  connect yumdrake inbox
  connect yumdrake_agents agent
  pass "Core is connected with both tokens"
}

refresh() {
  local answer
  answer="$(rpc inbox.refresh </dev/null)" || abort "the Inbox could not be refreshed"
  jq -e '.errors == []' <<<"$answer" >/dev/null || abort "the Inbox: $(jq -r '.errors | join("; ")' <<<"$answer")"
}

# The run numbers of the Yumdrake items in the Inbox, as a JSON list.
listed_runs() {
  rpc inbox.list <<<'{}' | jq -c '[.[] | select(.source == "yumdrake") | .external_id | split("/") | last | tonumber] | sort'
}

scenario_inbox() {
  refresh
  local listed
  listed="$(listed_runs)"
  if [[ $listed == "[$run_a]" ]]; then
    pass "the Inbox has the owner's failed run $run_a and not the other user's run $run_b"
  else
    fail "the Inbox lists runs $listed, want only the owner's run $run_a"
  fi
  item="$(rpc inbox.list <<<'{}' | jq -r --arg end "/$run_a" '.[] | select(.external_id | endswith($end)) | .id')"
  [[ -n $item ]] || abort "no Inbox item of run $run_a"
}

# An agent on the item, in a terminal as an app opens one: `yard run` on a pty.
scenario_agent() {
  echo "$run_a" >"$work/agent/run"
  local before session state path _
  before="$(api inbox GET '/api/v1/runs?limit=100' | jq '.runs | length')"
  session="$(jq -n --arg item "$item" '{workspace:{kind:"scratch"},source_item_id:$item}' | rpc sessions.create | jq -r .id)" ||
    abort "no agent was started on the item"
  for _ in $(seq 1 300); do
    state="$(jq -n --arg id "$session" '{id:$id}' | rpc sessions.get)"
    [[ "$(jq -r .state <<<"$state")" != preparing ]] && break
    sleep 0.2
  done
  path="$(jq -r .path <<<"$state")"
  api inbox GET "/api/v1/runs/$run_a/handoff" >"$work/handoff.json"
  if python3 -I -c '
import json, sys
prompt = json.load(open(sys.argv[1]))["prompt"]
brief = open(sys.argv[2]).read()
sys.exit(0 if prompt and prompt[:60000] in brief else 1)
' "$work/handoff.json" "$path/.switchyard/brief.md"; then
    pass "the agent's brief holds what /handoff gives"
  else
    fail "the agent's brief does not hold the handoff of run $run_a"
  fi

  "${core_env[@]}" python3 -I -c '
import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], [sys.argv[1], "run", sys.argv[2]])
with open(sys.argv[3], "wb", buffering=0) as screen:
    while True:
        try:
            data = os.read(fd, 65536)
        except OSError:
            break
        if not data:
            break
        screen.write(data)
' "$yard_bin" "$session" "$work/terminal.out" </dev/null &
  terminal_pid=$!
  for _ in $(seq 1 600); do
    [[ -e $work/agent/done ]] && break
    sleep 0.2
  done
  if [[ ! -e $work/agent/done ]]; then
    tail -n 20 "$work/terminal.out" "$work/core.log" >&2 || true
    abort "the agent did not finish"
  fi
  check_agent "$before" "$path"
  # The item is listed as long as an agent is on it, so that agent is finished and removed: only
  # the later run can then take the item out of the Inbox.
  jq -n --arg id "$session" '{id:$id,steps:{open_draft_pr:false,comment_back:false,export_to_obsidian:false,remove_worktree:false}}' |
    rpc sessions.finish >/dev/null || abort "the agent was not finished"
  # Its terminal ends with it, and the number may then be another process's.
  terminal_pid=""
  jq -n --arg id "$session" '{ids:[$id]}' | rpc sessions.remove | jq -e --arg id "$session" '.removed == [$id]' >/dev/null ||
    abort "the agent was not removed"
}

# The owner's token is not even a part of any file Core or the agent wrote. Only Core's secret
# store has it, in the file named for the connector; finding it there shows the search works.
check_owner_token_kept() { # the session's folder
  local store="$work/secrets/switchyard-connector.yumdrake" found status=0
  grep -qF -f <(token_of inbox) "$store" || abort "Core's secret store does not hold the owner's token in $store"
  # The token reaches grep as a file, never as an argument, and only names are printed.
  found="$(grep -rlF -f <(token_of inbox) "$work/home" "$1" "$work/agent" "$work/data" "$work/core.log")" || status=$?
  if [[ $status -eq 1 && -z $found ]]; then
    pass "no file of the agent's or of Core's holds the owner's token, but its secret store ($store)"
  else
    fail "the owner's token is in, or the search failed (grep $status): $found"
  fi
}

check_agent() { # runs before the agent, the session's folder
  local out="$work/agent" mine owners
  mine="$(printf '%s' "$(token_of agent)" | sha256sum | cut -d' ' -f1)"
  owners="$(printf '%s' "$(token_of inbox)" | sha256sum | cut -d' ' -f1)"
  if [[ "$(cat "$out/server")" == "$server" && "$(cat "$out/token.sha")" == "$mine" ]] && ! grep -qxF "$owners" "$out/env.sha"; then
    pass "the agent has the server and the agents' token, and the owner's token in no variable"
  else
    fail "the agent's variables are not the server and the agents' token alone (server: '$(cat "$out/server")')"
  fi
  check_owner_token_kept "$2"
  if [[ "$(cat "$out/whoami.code")" == 0 ]] && grep -qE '^Name: +Switchyard Agents$' "$out/whoami"; then
    pass "the agent's yumdrake whoami names the agents' login"
  else
    fail "the agent's yumdrake whoami: exit $(cat "$out/whoami.code"): $(head -n 4 "$out/whoami")"
  fi
  if [[ "$(cat "$out/log.code")" == 0 ]] && jq -e '[.lines[].text | select(test("exit"; "i"))] | length > 0' "$out/log.json" >/dev/null; then
    pass "the agent's yumdrake runs log $run_a -o json gives it the log"
  else
    fail "the agent did not read the log of run $run_a: exit $(cat "$out/log.code"): $(tail -n 3 "$out/log.err")"
  fi
  local code after
  code="$(cat "$out/run.code")"
  after="$(api inbox GET '/api/v1/runs?limit=100' | jq '.runs | length')"
  if [[ $code == 6 && $1 == "$after" ]] && grep -qF 'This token is read-only' "$out/run.out"; then
    pass "the agent's yumdrake run exits 6, the token being read-only, and starts nothing"
  else
    fail "the agent's yumdrake run: exit $code (want 6), $1 runs before and $after after: $(tail -n 3 "$out/run.out")"
  fi
}

# Sets run_later, which covers run_a.
scenario_later_success() {
  run_later="$(deploy_api a dev 1.4.2)" || abort "the owner could not start the later run"
  expect_state "$run_later" succeeded "a later deploy of a good version"
}

scenario_settled() {
  local listed
  listed="$(listed_runs)"
  [[ $listed == "[$run_a]" ]] || abort "before the refresh the Inbox lists $listed, want the run $run_a"
  refresh
  listed="$(listed_runs)"
  if [[ $listed == "[]" ]]; then
    pass "after the later success the item of run $run_a is gone"
  else
    fail "after the later success the Inbox still lists $listed"
  fi
}

main() {
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  trap 'exit 1' PIPE
  take_lock
  refuse_leftovers
  # Containers read files of the checkout as other users. What is secret is in $work, which mktemp makes private.
  umask 022
  mkdir -p "$cache"
  # Core's sockets are in it, and their paths must stay short whatever TMPDIR is.
  work="$(mktemp -d /tmp/sy-yumdrake.XXXXXX)"
  checkout
  build_core
  start_yumdrake
  build_cli
  make_identities
  scenario_failed_runs
  start_core
  scenario_connect
  scenario_inbox
  scenario_agent
  scenario_later_success
  scenario_settled
}

main
