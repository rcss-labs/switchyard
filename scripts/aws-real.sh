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
sandbox=333333333333
# How much earlier the stand-in says an alarm fired than it did, so that the two minutes an alarm
# must have fired take half a minute of the run. It says the true time until Core has been seen not
# to list the alarms.
earlier=90

usage() {
  cat <<U
usage: scripts/aws-real.sh [-h|--help]

Starts Floci ($floci_image) on a free loopback port, builds Switchyard's Core and starts it with a
temporary home that has three SSO profiles with invented accounts, one of them switched off. A
stand-in named \`aws\`, first on Core's PATH, answers who a profile is and what costs are unusual
(there are none) itself, and passes the CloudWatch questions to the real \`aws\` command on Floci
with test keys. It checks:
  - a firing alarm with the tag is in the Inbox once it has fired for two minutes, and not before;
    one without the tag is not
  - alarms of a second region and of a second account are there too
  - the brief of an agent on an alarm names the AWS profile to use
  - an alarm that is set to OK leaves the Inbox
  - about costs AWS is asked exactly once for each profile that is on, also after several refreshes
    and a restart of Core, and never for the one that is off
  - Core ran no \`aws\` command but the four questions (sts get-caller-identity, cloudwatch
    describe-alarms, cloudwatch list-tags-for-resource, ce get-anomalies) and the version, so no
    role is taken and no login is started

Once Core has been seen not to list the alarms, the stand-in says each fired $earlier seconds earlier than
it did, so that the run does not wait two minutes. SSO logins and cost anomalies are not part of it: Floci has neither.

The container and the temporary folder are removed at the end, also after a failure or Ctrl-C.
Floci's image stays. A run takes about a minute, and longer when Core is built.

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
  elif [[ -e $work/core.log ]]; then
    say "Core's log is empty" >&2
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
  rm -f "$core_socket" # so that a new Core is waited for, not the old one's socket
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

# Run in a subshell, where the count of `fail` is lost: it returns 1 and the caller counts.
remove_floci() {
  local left
  docker rm -f -v "$container" >/dev/null 2>&1 || true # it may never have been made
  if ! left="$(docker ps -aq --filter "name=^${container}\$")"; then
    fail "Docker did not say whether the container $container is left"
    return 1
  fi
  if [[ -n $left ]]; then
    fail "the container $container is left"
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
}

# Like every `aws` here, with an empty home: even `--version` reads ~/.aws/config.
require_aws_2() {
  real_aws="$(command -v aws)"
  [[ "$(env -i PATH=/usr/bin:/bin HOME="$work/awshome" AWS_CONFIG_FILE=/dev/null AWS_SHARED_CREDENTIALS_FILE=/dev/null \
    "$real_aws" --version 2>&1)" == aws-cli/2.* ]] || die "the AWS CLI, version 2, is required" 3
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

# The `aws` that Core finds. Every command it was given is in $work/aws.log: one line
# of verdict, profile, region, question and all arguments, tab between them.
write_standin() {
  printf 'real_aws=%q\nendpoint=%q\nlog=%q\nhome=%q\nproduction=%q\nstaging=%q\nsandbox=%q\nearlier_file=%q\nfailures_file=%q\n' \
    "$real_aws" "$endpoint" "$work/aws.log" "$work/awshome" "$production" "$staging" "$sandbox" "$work/earlier" "$work/aws.failed" >"$work/bin/aws.env"
  : >"$work/aws.log"
  echo 0 >"$work/earlier"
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
record() { printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$profile" "$region" "${words[*]-}" "$given" >>"$log"; }
refuse() {
  record refused
  echo "aws stand-in: refused: $1" >&2
  exit 252
}
# Core asks for the version to tell an old CLI; that asks AWS nothing.
if [[ ${args[*]-} == --version && -z $profile ]]; then
  record version
  exec env -i PATH=/usr/bin:/bin HOME="$home" "$real_aws" --version
fi
case $profile in
  production) account=$production ;;
  staging) account=$staging ;;
  sandbox) account=$sandbox ;;
  *) refuse "no test profile '$profile'" ;;
esac
# Nothing of what Core set is passed on: test keys, Floci and no configuration.
on_floci() {
  env -i PATH=/usr/bin:/bin HOME="$home" AWS_CONFIG_FILE=/dev/null AWS_SHARED_CREDENTIALS_FILE=/dev/null \
    AWS_EC2_METADATA_DISABLED=true AWS_ACCESS_KEY_ID="$account" AWS_SECRET_ACCESS_KEY=test AWS_MAX_ATTEMPTS=1 \
    "$real_aws" "${args[@]}" --endpoint-url "$endpoint" --cli-connect-timeout 5 --cli-read-timeout 10
}
# A failure is written down, so that the run can name it instead of only running out of time.
ask_floci() {
  local answer error code=0
  error="$(mktemp "$home/error.XXXXXX")"
  answer="$(on_floci 2>"$error")" || code=$?
  if ((code)); then
    printf '%s with %s in %s: exit %s: %s\n' "${words[*]}" "$profile" "$region" "$code" \
      "$(grep . "$error" | tail -n 1)" >>"$failures_file"
    cat "$error" >&2
  fi
  rm -f "$error"
  printf '%s\n' "$answer"
  return "$code"
}
case "${words[*]-}" in
  'sts get-caller-identity')
    record allowed
    printf '{"UserId": "test", "Account": "%s", "Arn": "arn:aws:iam::%s:user/test"}\n' "$account" "$account" ;;
  'cloudwatch describe-alarms')
    record allowed
    answer="$(ask_floci)"
    python3 -I -c '
import datetime, json, sys
answer = json.load(sys.stdin)
for alarms in answer.values():
    for alarm in alarms if isinstance(alarms, list) else []:
        for key in ("StateTransitionedTimestamp", "StateUpdatedTimestamp"):
            if key in alarm:
                at = datetime.datetime.fromisoformat(alarm[key]) - datetime.timedelta(seconds=int(sys.argv[1]))
                alarm[key] = at.isoformat()
print(json.dumps(answer))
' "$(cat "$earlier_file")" <<<"$answer" ;;
  'cloudwatch list-tags-for-resource')
    record allowed
    ask_floci ;;
  # Floci does not know this one.
  'ce get-anomalies')
    record allowed
    echo '{"Anomalies": []}' ;;
  *) refuse "not one of the four questions: ${words[*]-}" ;;
esac
E
}

# Names a failure of AWS itself, which Core would only show by listing nothing.
aws_answers() {
  [[ ! -s $work/aws.failed ]] || abort "AWS (Floci) failed: $(head -n 1 "$work/aws.failed")"
}

# The stand-in is what the last checks rest on, so it is tried before Core uses it.
scenario_standin() {
  local firing code=0
  firing="$("$work/bin/aws" cloudwatch describe-alarms --profile staging --region eu-west-1 --output json |
    jq -c .MetricAlarms)" || abort "the stand-in aws did not reach Floci"
  [[ $firing == '[]' ]] || abort "a new Floci already has the alarms $firing"
  "$work/bin/aws" sso login --profile staging >/dev/null 2>&1 || code=$?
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

# A home with three SSO profiles, in both of the two forms, of two logins that nothing answers.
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

[profile sandbox]
sso_session = test
sso_account_id = $sandbox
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
    "$core_bin" >>"$work/core.log" 2>&1 </dev/null &
  core_pid=$!
  local _
  for _ in $(seq 1 100); do
    [[ -S $core_socket ]] && break
    kill -0 "$core_pid" 2>/dev/null || break
    sleep 0.1
  done
  [[ -S $core_socket ]] || abort "Core did not start"
}

# rpc METHOD, parameters on stdin (none: </dev/null): prints the result. A request that fails ends
# the run here, with a FAIL line and the end of Core's log, wherever it was made.
rpc() {
  python3 -I -c '
import json, socket, sys
try:
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(60)
    s.connect(sys.argv[1])
    params = json.loads(sys.stdin.read().strip() or "null")
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[2], "params": params}) + "\n").encode())
    answer = json.loads(s.makefile("rb").readline())
except (OSError, ValueError) as error:
    sys.exit("rpc " + sys.argv[2] + ": " + str(error))
if "error" in answer:
    sys.exit("rpc " + sys.argv[2] + ": " + answer["error"].get("message", ""))
print(json.dumps(answer["result"]))
' "$core_socket" "$1" || abort "the request $1 to Core failed"
}

scenario_connect() {
  local answer
  answer="$(rpc system.ping </dev/null)"
  jq -e '.capabilities | index("aws_inbox")' <<<"$answer" >/dev/null ||
    abort "this Core does not offer AWS in the Inbox: system.ping has no capability aws_inbox"
  rpc settings.save >/dev/null <<<'{"settings":{"aws":{"regions":["eu-west-1","eu-central-1"],"alarms":true,
    "tag_key":"switchyard","tag_value":"","costs":true,"cost_profiles":[],"cost_min_usd":5,
    "profiles":[{"name":"sandbox","on":false}]}}}'
  answer="$(rpc connectors.connect <<<'{"name":"aws"}')"
  jq -e '.state == "connected"' <<<"$answer" >/dev/null || abort "AWS is $(jq -c '{state, problem}' <<<"$answer")"
  answer="$(rpc aws.profiles <<<'{}')"
  jq -e --arg p "$production" --arg s "$staging" --arg x "$sandbox" \
    '[.profiles[] | [.name, .account_id, .on]] | sort ==
      [["production", $p, true], ["sandbox", $x, false], ["staging", $s, true]]' \
    <<<"$answer" >/dev/null || abort "want production and staging on and sandbox off: $(jq -c .profiles <<<"$answer")"
  pass "Core is connected to AWS with the two profiles that are on"
}

refresh() {
  local answer
  answer="$(rpc inbox.refresh </dev/null)"
  jq -e '.errors == []' <<<"$answer" >/dev/null || abort "the Inbox: $(jq -r '.errors | join("; ")' <<<"$answer")"
}

# The ARNs of the AWS items in the Inbox, as a sorted JSON list.
listed_alarms() {
  rpc inbox.list <<<'{}' | jq -c '[.[] | select(.source == "aws") | .external_id] | sort'
}

expected() { jq -nc '$ARGS.positional | sort' --args "$@"; }

# Whether Core asked for the alarms of every profile and region at least this often.
alarms_asked() {
  local profile region
  for profile in production staging; do
    for region in eu-west-1 eu-central-1; do
      (($(grep -c "^allowed"$'\t'"$profile"$'\t'"$region"$'\t'"cloudwatch describe-alarms"$'\t' "$work/aws.log" || true) >= $1)) ||
        return 1
    done
  done
}

# With the true times the alarms have only just fired. A second round of questions begins only
# after the first is over, so by then Core has had every answer and has made of it what it will.
scenario_not_yet() {
  local listed deadline=$((SECONDS + 100))
  until alarms_asked 2; do
    ((SECONDS < deadline)) || abort "Core did not ask for the alarms twice"
    refresh
    aws_answers
  done
  listed="$(listed_alarms)"
  [[ $listed == '[]' ]] ||
    abort "$((SECONDS - fired_at)) s after they fired, the Inbox already lists $listed"
}

scenario_listed() {
  local want listed="" reported
  # A rule of six minutes instead of two would have the age AWS reports reach 360 s first.
  local deadline=$((fired_at + 360 - earlier - 20))
  want="$(expected "$orders" "$payments" "$checkout")"
  say "waiting for the alarms to be reported as firing for two minutes"
  echo "$earlier" >"$work/earlier.new"
  mv "$work/earlier.new" "$work/earlier"
  while ((SECONDS < deadline)); do
    refresh
    aws_answers
    listed="$(listed_alarms)"
    # On the high side, as the alarms fired after fired_at.
    reported=$((SECONDS - fired_at + earlier))
    if ((reported < 119)); then
      [[ $listed == '[]' ]] || abort "AWS reports $reported s of firing and the Inbox already lists $listed"
    fi
    [[ $listed == "$want" ]] && break
    sleep 1
  done
  [[ $listed == "$want" ]] ||
    abort "with AWS reporting $((SECONDS - fired_at + earlier)) s of firing the Inbox lists $listed, want $want"
  pass "no alarm was listed while the age AWS reported was under two minutes, and they were before it reached six"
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
    aws_answers
    listed="$(listed_alarms)"
    [[ $listed == "$want" ]] && break
    sleep 1
  done
  [[ $listed == "$want" ]] || abort "after orders-5xx is OK the Inbox lists $listed, want $want"
  pass "the alarm that is OK again left the Inbox, and the others stayed"
}

# How often Core asked this question with this profile.
times_asked() { # profile, question
  awk -F'\t' -v p="$1" -v q="$2" '$1 == "allowed" && $2 == p && $4 == q' "$work/aws.log" | wc -l
}

# Waits, at most a minute, until Core has asked it more often than it had.
wait_asked() { # profile, question, how often it had
  local deadline=$((SECONDS + 60))
  while (($(times_asked "$1" "$2") <= $3)); do
    aws_answers
    ((SECONDS < deadline)) || abort "Core did not ask '$2' with the profile $1 in 60 s"
    sleep 0.2
  done
}

costs_asked_once() { # when
  local profile asked
  for profile in production staging; do
    asked="$(times_asked "$profile" 'ce get-anomalies')"
    [[ $asked -eq 1 ]] || abort "$1, costs of $profile were asked about $asked times, not once"
  done
  asked="$(times_asked sandbox 'ce get-anomalies')"
  [[ $asked -eq 0 ]] || abort "$1, costs of the profile that is off were asked about"
  pass "$1, costs were asked about once for production and for staging, never for sandbox"
}

scenario_costs() {
  local _ before
  wait_asked production 'ce get-anomalies' 0
  wait_asked staging 'ce get-anomalies' 0
  for _ in 1 2 3; do refresh; done
  costs_asked_once "after several refreshes"
  stop_core
  before="$(times_asked staging 'cloudwatch describe-alarms')"
  start_core
  # The loop of the new Core is at work once it asks about alarms; it looks at costs as early.
  wait_asked staging 'cloudwatch describe-alarms' "$before"
  for _ in 1 2 3; do refresh; done
  [[ $(listed_alarms) == "$(expected "$payments" "$checkout")" ]] ||
    abort "after a restart the Inbox lists $(listed_alarms)"
  costs_asked_once "after a restart of Core"
}

# Every command that Core gave to `aws`, over the whole run.
scenario_commands() {
  local other profile region
  aws_answers
  other="$(awk -F'\t' '$1 != "allowed" && $1 != "version"' "$work/aws.log")"
  if [[ -z $other ]] && ! grep -qiE 'assume|role|login|configure' "$work/aws.log"; then
    pass "Core ran only the four questions and the version: no role, no login"
  else
    fail "Core ran an aws command that is not allowed:"
    grep -iE $'^refused\t|assume|role|login|configure' "$work/aws.log" >&2 || printf '%s\n' "$other" >&2
  fi
  # Without this, a Core that never reached the stand-in would pass.
  for profile in production staging; do
    for region in eu-west-1 eu-central-1; do
      grep -q "^allowed"$'\t'"$profile"$'\t'"$region"$'\t'"cloudwatch describe-alarms"$'\t' "$work/aws.log" ||
        fail "the stand-in aws was not asked for the alarms of $profile in $region"
    done
  done
  if grep -q $'\tsandbox\t' "$work/aws.log"; then
    fail "AWS was asked something with the profile that is off"
  fi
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
  require_aws_2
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
  scenario_not_yet
  scenario_listed
  scenario_brief
  scenario_ok_again
  scenario_costs
  scenario_commands
}

main
