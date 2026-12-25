#!/usr/bin/env bash
# Switchyard's AWS alarms against a real `aws` command on Floci, a local AWS emulator. Nothing
# real is read or changed: the accounts are invented, the keys are test keys, and no AWS account
# is reached.
#
# Switchyard is a Core of this tree with a home, data folder, socket and secret store of its own,
# all in a temporary folder. Nothing of a Switchyard that is running here is read or changed.
# Every `scenario_*` function prints PASS or FAIL lines.
set -euo pipefail
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404)); then
  echo "aws-real: bash 4.4 or newer is needed (macOS ships 3.2: brew install bash)" >&2
  exit 3
fi
# A failed request inside $(...) stops the script too.
shopt -s inherit_errexit

floci_image=floci/floci:2.6.0
# Invented accounts. Floci takes a 12-digit access key for the account it belongs to.
production=111111111111
staging=222222222222

usage() {
  cat <<U
usage: scripts/aws-real.sh [-h|--help]

Starts Floci ($floci_image) on a free loopback port, builds Switchyard's Core and starts it with a
temporary home that has two SSO profiles with invented accounts. A stand-in named \`aws\`, first on
Core's PATH, turns the profile into test keys for the real \`aws\` command on Floci. It checks:
  - a firing alarm with the tag is in the Inbox once it has fired for two minutes, and not before;
    one without the tag is not
  - alarms of a second region and of a second account are there too
  - the brief of an agent on an alarm names the AWS profile to use
  - an alarm that is set to OK leaves the Inbox
  - Core asked AWS only what it may (sts get-caller-identity, cloudwatch describe-alarms,
    cloudwatch list-tags-for-resource, ce get-anomalies), and about costs at most once for each
    profile

SSO logins and cost anomalies are not part of it: Floci has neither, so the stand-in answers that
there are no anomalies.

The container and the temporary folder are removed at the end, also after a failure or Ctrl-C.
Floci's image stays. A run takes about three minutes, and longer when Core is built.

Needs Linux (elsewhere Core would use the owner's key store), Docker, the AWS CLI version 2, curl,
jq, python3 and cargo.

Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here, 130 interrupted.
U
}

case "${1:-}" in
  '') ;;
  -h|--help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }

work=""
container=""
core_pid=""
core_socket=""
failures=0
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# A reader that went away (`| tee` and Ctrl-C) must not stop the cleanup at its first line.
say() { echo "aws-real: $1" || true; }
pass() { say "PASS: $1"; }
fail() { say "FAIL: $1" >&2; failures=$((failures + 1)); }
die() { say "$1" >&2; exit "${2:-1}"; }
# A check that nothing later can do without.
abort() {
  fail "$1"
  if [[ -s $work/core.log ]]; then
    say "the end of Core's log:" >&2
    tail -n 20 "$work/core.log" >&2 || true
  fi
  if [[ -s $work/aws.log ]]; then
    say "the last questions Core asked AWS:" >&2
    tail -n 10 "$work/aws.log" >&2 || true
  fi
  exit 1
}

stop_core() {
  local _
  [[ -n $core_pid ]] || return 0
  if kill "$core_pid" 2>/dev/null; then
    for _ in $(seq 1 50); do
      kill -0 "$core_pid" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL "$core_pid" 2>/dev/null || true
  fi
  wait "$core_pid" 2>/dev/null || true
  core_pid=""
}

# A command that Core had running outlives it, and would write into $work after it is removed.
# All that Core started, and only that, has its home under $work.
stop_stragglers() {
  local signal pids _
  [[ -n $work ]] || return 0
  for signal in TERM KILL; do
    for _ in $(seq 1 20); do
      pids="$(grep -lsaF "HOME=$work/" /proc/[0-9]*/environ | cut -d/ -f3 || true)"
      [[ -n $pids ]] || return 0
      # shellcheck disable=SC2086 # one argument for each number.
      kill -s "$signal" $pids 2>/dev/null || true
      sleep 0.1
    done
  done
  fail "processes of this run are left: $pids"
}

remove_floci() {
  local left
  docker rm -f -v "$container" >/dev/null 2>&1 || true # it may never have been made
  if ! left="$(docker ps -aq --filter "name=^${container}\$")"; then
    fail "Docker did not say whether the container $container is left"
  elif [[ -n $left ]]; then
    fail "the container $container is left"
  else
    pass "no container of this run is left"
  fi
}

cleanup() {
  local status=$?
  trap - EXIT
  # A second Ctrl-C, or a reader that is gone, must not leave half of it behind.
  trap '' INT TERM HUP PIPE
  stop_core
  stop_stragglers
  if [[ -n $container ]]; then
    # In a process group of its own, so that a Ctrl-C at the terminal does not reach docker.
    set -m
    remove_floci </dev/null &
    wait "$!" || failures=$((failures + 1))
    set +m
  fi
  if [[ -n $work ]] && ! rm -rf "$work"; then
    fail "$work could not be removed"
  fi
  [[ $status -ne 0 && $status -ne 3 && $status -ne 130 ]] && status=1
  [[ $failures -gt 0 && $status -eq 0 ]] && status=1
  if [[ $status -eq 0 ]]; then say "all checks passed"; else say "failed (exit $status)" >&2; fi
  exit "$status"
}

require_tools() {
  local tool
  [[ "$(uname -s)" == Linux ]] || die "needs Linux: elsewhere Core would use the owner's key store" 3
  for tool in docker aws curl jq python3 cargo; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
  docker info >/dev/null 2>&1 || die "Docker is not available" 3
  real_aws="$(command -v aws)"
  [[ "$("$real_aws" --version 2>&1)" == aws-cli/2.* ]] || die "the AWS CLI, version 2, is required" 3
}

# Built with nothing of the caller's environment but what cargo needs.
build_core() {
  say "building Switchyard's Core"
  local keep=(HOME="$HOME" PATH="$PATH" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-5}") name
  for name in CARGO_HOME RUSTUP_HOME CARGO_TARGET_DIR; do
    [[ -z ${!name:-} ]] || keep+=("$name=${!name}")
  done
  (cd "$root" && env -i "${keep[@]}" cargo build -q -p switchyard-core) || abort "Core did not build"
  core_bin="${CARGO_TARGET_DIR:-$root/target}/debug/switchyard-core"
}

# ---- Floci and the two ways to it ----------------------------------------------

start_floci() {
  local name="switchyard-aws-${work##*.}" address _
  docker image inspect "$floci_image" >/dev/null 2>&1 || docker pull -q "$floci_image" >/dev/null ||
    abort "$floci_image could not be pulled"
  container="$name"
  # Docker picks the port, so that it is free.
  docker run -d --name "$container" -p 127.0.0.1::4566 "$floci_image" >/dev/null || abort "Floci did not start"
  address="$(docker port "$container" 4566/tcp | head -n 1)"
  endpoint="http://127.0.0.1:${address##*:}"
  for _ in $(seq 1 120); do
    curl -fsS --max-time 2 -o /dev/null "$endpoint/_localstack/health" 2>/dev/null && break
    sleep 0.5
  done
  curl -fsS --max-time 2 -o /dev/null "$endpoint/_localstack/health" || {
    docker logs --tail 20 "$container" >&2 || true
    abort "Floci does not answer on $endpoint"
  }
  say "Floci answers on $endpoint"
}

# The real `aws`, on Floci, with nothing of the caller's environment or configuration.
floci_aws() { # account, region, arguments
  local account="$1" region="$2"
  shift 2
  env -i PATH=/usr/bin:/bin HOME="$work/awshome" AWS_CONFIG_FILE=/dev/null AWS_SHARED_CREDENTIALS_FILE=/dev/null \
    AWS_EC2_METADATA_DISABLED=true AWS_ACCESS_KEY_ID="$account" AWS_SECRET_ACCESS_KEY=test \
    "$real_aws" --endpoint-url "$endpoint" --region "$region" --output json --no-cli-pager "$@"
}

# The `aws` that Core finds. What it was asked, and what it refused, is in $work/aws.log: one line
# of verdict, profile, region, question and all arguments, tab between them.
write_standin() {
  printf 'real_aws=%q\nendpoint=%q\nlog=%q\nhome=%q\nproduction=%q\nstaging=%q\n' \
    "$real_aws" "$endpoint" "$work/aws.log" "$work/awshome" "$production" "$staging" >"$work/bin/aws.env"
  : >"$work/aws.log"
  cat >"$work/bin/aws" <<'E'
#!/usr/bin/env bash
set -euo pipefail
. "${0%/*}/aws.env"
profile="" region="" words=() args=()
given="$(printf ' %q' "$@")"
while (($#)); do
  case $1 in
    --profile) profile="${2:-}"; shift "$(($# > 1 ? 2 : 1))" ;;
    --profile=*) profile="${1#*=}"; shift ;;
    --region=*) region="${1#*=}"; args+=("$1"); shift ;;
    --region|--output|--query|--endpoint-url|--color|--ca-bundle|--cli-read-timeout|--cli-connect-timeout|--cli-binary-format)
      [[ $1 != --region ]] || region="${2:-}"
      args+=("$1" "${2:-}"); shift "$(($# > 1 ? 2 : 1))" ;;
    -*) args+=("$1"); shift ;;
    *) ((${#words[@]} >= 2)) || words+=("$1"); args+=("$1"); shift ;;
  esac
done
# Core asks for the version to tell an old CLI; that asks AWS nothing.
if [[ ${args[*]-} == --version && -z $profile ]]; then
  exec env -i PATH=/usr/bin:/bin HOME="$home" "$real_aws" --version
fi
record() { printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$profile" "$region" "${words[*]-}" "$given" >>"$log"; }
refuse() {
  record refused
  echo "aws stand-in: refused: $1" >&2
  exit 252
}
case $profile in
  production) account=$production ;;
  staging) account=$staging ;;
  *) refuse "no test profile '$profile'" ;;
esac
case "${words[*]-}" in
  'sts get-caller-identity'|'cloudwatch describe-alarms'|'cloudwatch list-tags-for-resource')
    record allowed
    exec env -i PATH=/usr/bin:/bin HOME="$home" AWS_CONFIG_FILE=/dev/null AWS_SHARED_CREDENTIALS_FILE=/dev/null \
      AWS_EC2_METADATA_DISABLED=true AWS_ACCESS_KEY_ID="$account" AWS_SECRET_ACCESS_KEY=test \
      "$real_aws" "${args[@]}" --endpoint-url "$endpoint" ;;
  # Floci does not know this one.
  'ce get-anomalies')
    record allowed
    echo '{"Anomalies": []}' ;;
  *) refuse "not one of the four questions: ${words[*]-}" ;;
esac
E
}

# The stand-in is what the last checks rest on, so it is tried before Core uses it.
scenario_standin() {
  local account code=0
  account="$("$work/bin/aws" sts get-caller-identity --profile staging --region eu-west-1 --output json | jq -r .Account)" ||
    abort "the stand-in aws did not reach Floci"
  [[ $account == "$staging" ]] || abort "the stand-in aws answers account $account for the profile staging"
  "$work/bin/aws" s3 ls --profile staging >/dev/null 2>&1 || code=$?
  [[ $code -ne 0 ]] && grep -q $'^refused\tstaging\t' "$work/aws.log" ||
    abort "the stand-in aws did not refuse a command that is not allowed"
  : >"$work/aws.log"
  pass "the stand-in aws reaches Floci and refuses what is not one of the four questions"
}

# ---- the alarms ----------------------------------------------------------------

arn_of() { echo "arn:aws:cloudwatch:$2:$1:alarm:$3"; } # account, region, name

# A firing alarm, tagged when a fourth argument is given.
fire_alarm() { # account, region, name, [tag]
  local tags=()
  [[ -z ${4:-} ]] || tags=(--tags Key=switchyard,Value=yes)
  # Floci evaluates alarms: without `ignore` it puts one with no data back within seconds.
  floci_aws "$1" "$2" cloudwatch put-metric-alarm --alarm-name "$3" --namespace Switchyard/Test --metric-name Errors \
    --statistic Sum --period 60 --evaluation-periods 1 --threshold 5 --comparison-operator GreaterThanThreshold \
    --treat-missing-data ignore "${tags[@]}" >/dev/null || abort "the alarm $3 was not made"
  floci_aws "$1" "$2" cloudwatch set-alarm-state --alarm-name "$3" --state-value ALARM \
    --state-reason "3 datapoints were greater than 5" >/dev/null || abort "the alarm $3 was not set off"
}

# Sets fired_at, orders, payments and checkout.
scenario_alarms_fire() {
  orders="$(arn_of "$production" eu-west-1 orders-5xx)"
  payments="$(arn_of "$production" eu-central-1 payments-latency)"
  checkout="$(arn_of "$staging" eu-west-1 checkout-errors)"
  fired_at=$SECONDS
  fire_alarm "$production" eu-west-1 orders-5xx tagged
  fire_alarm "$production" eu-west-1 untagged-5xx
  fire_alarm "$production" eu-central-1 payments-latency tagged
  fire_alarm "$staging" eu-west-1 checkout-errors tagged
  local firing
  firing="$(floci_aws "$production" eu-west-1 cloudwatch describe-alarms --state-value ALARM |
    jq -c '[.MetricAlarms[].AlarmName] | sort')"
  [[ $firing == '["orders-5xx","untagged-5xx"]' ]] || abort "Floci has $firing firing in eu-west-1"
  pass "four alarms fire on Floci: three with the tag and one without"
}

# ---- Switchyard ------------------------------------------------------------------

# A home with two SSO profiles, one in each of the two forms, of two logins that nothing answers.
write_home() {
  mkdir -p "$work/home/.aws"
  cat >"$work/home/.aws/config" <<E
[profile production]
sso_session = test
sso_account_id = $production
sso_role_name = ReadOnly
region = eu-west-1

[sso-session test]
sso_start_url = https://one.example.invalid/start
sso_region = eu-west-1

[profile staging]
sso_start_url = https://two.example.invalid/start
sso_region = eu-west-1
sso_account_id = $staging
sso_role_name = ReadOnly
region = eu-west-1
E
  # The login shell that Core asks for the agents' PATH reads this.
  # shellcheck disable=SC2016 # $PATH is for the shell that reads the file.
  printf 'export PATH="%s:$PATH"\n' "$work/bin" >"$work/home/.profile"
  printf '[user]\n\tname = e2e\n\temail = e2e@example.invalid\n[init]\n\tdefaultBranch = main\n' >"$work/home/.gitconfig"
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
  # Core asks it for its version; no agent is started.
  printf '#!/bin/sh\necho "2.1.300 (Claude Code)"\n' >"$work/bin/fake-agent"
}

start_core() {
  core_socket="$work/run/core.sock"
  # Nothing of the caller's: no token, no AWS variable, no session bus, and a home of its own, so
  # the only AWS configuration is the one written above.
  env -i HOME="$work/home" USER=e2e SHELL=/bin/bash PATH="$work/bin:/usr/bin:/bin" TERM=xterm-256color \
    XDG_RUNTIME_DIR="$work/run" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent DOCKER_HOST=unix:///nonexistent \
    SWITCHYARD_SOCKET="$core_socket" SWITCHYARD_DATA_DIR="$work/data" SWITCHYARD_AGENT_SOCKET_DIR="$work/agents" \
    SWITCHYARD_SECRET_STORE=secret-service SWITCHYARD_CLAUDE="$work/bin/fake-agent" SWITCHYARD_CODEX=/bin/false \
    "$core_bin" >"$work/core.log" 2>&1 </dev/null &
  core_pid=$!
  local _
  for _ in $(seq 1 100); do
    [[ -S $core_socket ]] && break
    kill -0 "$core_pid" 2>/dev/null || break
    sleep 0.1
  done
  [[ -S $core_socket ]] || abort "Core did not start"
}

# rpc METHOD, parameters on stdin (none: </dev/null): prints the result.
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

scenario_connect() {
  local answer
  answer="$(rpc system.ping </dev/null)" || abort "Core does not answer"
  jq -e '.capabilities | index("aws_inbox")' <<<"$answer" >/dev/null ||
    abort "this Core does not offer AWS in the Inbox: system.ping has no capability aws_inbox"
  rpc settings.save >/dev/null <<<'{"settings":{"aws":{"regions":["eu-west-1","eu-central-1"],"alarms":true,
    "tag_key":"switchyard","tag_value":"","costs":true,"cost_profiles":[],"cost_min_usd":5,"profiles":[]}}}' ||
    abort "the AWS settings were not saved"
  answer="$(rpc connectors.connect <<<'{"name":"aws"}')" || abort "AWS was not connected"
  jq -e '.state == "connected"' <<<"$answer" >/dev/null || abort "AWS is $(jq -c '{state, problem}' <<<"$answer")"
  answer="$(rpc aws.profiles <<<'{}')" || abort "Core does not list the AWS profiles"
  jq -e --arg p "$production" --arg s "$staging" \
    '[.profiles[] | select(.on) | [.name, .account_id]] | sort == [["production", $p], ["staging", $s]]' \
    <<<"$answer" >/dev/null || abort "the profiles are not production and staging, both on: $(jq -c .profiles <<<"$answer")"
  pass "Core is connected to AWS with both profiles"
}

refresh() {
  local answer
  answer="$(rpc inbox.refresh </dev/null)" || abort "the Inbox could not be refreshed"
  jq -e '.errors == []' <<<"$answer" >/dev/null || abort "the Inbox: $(jq -r '.errors | join("; ")' <<<"$answer")"
}

# The ARNs of the AWS items in the Inbox, as a sorted JSON list.
listed_alarms() {
  rpc inbox.list <<<'{}' | jq -c '[.[] | select(.source == "aws") | .external_id] | sort'
}

expected() { jq -nc '$ARGS.positional | sort' --args "$@"; }

scenario_listed() {
  local want listed="" age young=0 deadline=$((SECONDS + 300))
  want="$(expected "$orders" "$payments" "$checkout")"
  say "waiting for the alarms to have fired for two minutes"
  while ((SECONDS < deadline)); do
    refresh
    listed="$(listed_alarms)"
    # Whole seconds: one of them may be lost to rounding.
    age=$((SECONDS - fired_at))
    if ((age < 119)); then
      [[ $listed == '[]' ]] || abort "after $age s, under two minutes, the Inbox already lists $listed"
      young=1
    fi
    [[ $listed == "$want" ]] && break
    sleep 5
  done
  [[ $listed == "$want" ]] || abort "after $((SECONDS - fired_at)) s the Inbox lists $listed, want $want"
  ((young)) || abort "the Inbox was not read while the alarms were younger than two minutes"
  pass "no alarm was listed before it had fired for two minutes"
  pass "the tagged alarms of both regions and both accounts are listed, the one without the tag is not"
}

# The staging alarm, so that the profile is not merely the first one.
scenario_brief() {
  local item session state="" brief deadline
  item="$(rpc inbox.list <<<'{}' | jq -re --arg arn "$checkout" '.[] | select(.external_id == $arn) | .id')" ||
    abort "no Inbox item of $checkout"
  session="$(jq -n --arg item "$item" '{workspace:{kind:"scratch"},source_item_id:$item}' | rpc sessions.create | jq -re .id)" ||
    abort "no agent was made for the item"
  deadline=$((SECONDS + 60))
  while ((SECONDS < deadline)); do
    state="$(jq -n --arg id "$session" '{id:$id}' | rpc sessions.get | jq -r .state)"
    [[ $state != preparing ]] && break
    sleep 0.5
  done
  [[ $state != preparing ]] || abort "the agent's folder was not prepared in 60 s"
  brief="$(jq -n --arg id "$session" '{id:$id}' | rpc sessions.brief | jq -r '.markdown // empty')"
  if grep -qE 'Use the AWS profile [`"]?staging' <<<"$brief"; then
    pass "the brief of an agent on the staging alarm names the profile staging"
  else
    fail "the brief does not say to use the AWS profile staging (state $state)"
  fi
}

scenario_ok_again() {
  local want listed="" deadline
  floci_aws "$production" eu-west-1 cloudwatch set-alarm-state --alarm-name orders-5xx --state-value OK \
    --state-reason "back to normal" >/dev/null || abort "the alarm orders-5xx was not set to OK"
  want="$(expected "$payments" "$checkout")"
  # A refresh may only wait for a round that began before the change; the next one sees it.
  deadline=$((SECONDS + 60))
  while ((SECONDS < deadline)); do
    refresh
    listed="$(listed_alarms)"
    [[ $listed == "$want" ]] && break
    sleep 5
  done
  [[ $listed == "$want" ]] || abort "after orders-5xx is OK the Inbox lists $listed, want $want"
  pass "the alarm that is OK again left the Inbox, and the others stayed"
}

scenario_questions() {
  local refused profile region asked
  refused="$(grep -c '^refused' "$work/aws.log" || true)"
  if [[ $refused -eq 0 ]]; then
    pass "Core asked AWS only the four questions, each with a profile"
  else
    fail "$refused command(s) of Core were refused:"
    grep '^refused' "$work/aws.log" >&2
  fi
  # Without this, a Core that never reached the stand-in would pass both checks.
  for profile in production staging; do
    for region in eu-west-1 eu-central-1; do
      grep -q "^allowed"$'\t'"$profile"$'\t'"$region"$'\t'"cloudwatch describe-alarms"$'\t' "$work/aws.log" ||
        fail "the stand-in aws was not asked for the alarms of $profile in $region"
    done
    asked="$(awk -F'\t' -v p="$profile" '$2 == p && $4 == "ce get-anomalies"' "$work/aws.log" | wc -l)"
    if [[ $asked -le 1 ]]; then
      pass "costs of $profile were asked about $asked time(s), at most once"
    else
      fail "costs of $profile were asked about $asked times"
    fi
  done
}

main() {
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  trap 'exit 1' PIPE
  umask 077
  # Core's sockets are in it, and their paths must stay short whatever TMPDIR is.
  work="$(mktemp -d /tmp/sy-aws.XXXXXX)"
  local dir
  for dir in bin home awshome data run agents; do mkdir "$work/$dir"; done
  build_core
  start_floci
  write_standin
  write_home
  write_secret_store
  chmod 700 "$work/bin/"*
  scenario_standin
  start_core
  scenario_alarms_fire
  scenario_connect
  scenario_listed
  scenario_brief
  scenario_ok_again
  scenario_questions
}

main
