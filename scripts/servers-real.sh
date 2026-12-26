#!/usr/bin/env bash
# Switchyard's servers against a real sshd: an agent reaches it with `yard connect` through a
# Core of this tree. Every part is a container on a Docker network without a way out; the
# passwords and keys are made for the run and die with the containers.
#
# Switchyard is a Core of this tree in a container, with a home, data folder, socket and key
# store of its own. Nothing of a Switchyard that is running here, and nothing of the caller's
# ~/.ssh, ssh-agent or key store, is read or changed.
# Every `scenario_*` function prints PASS or FAIL lines.
set -euo pipefail
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404)); then
  echo "servers-real: bash 4.4 or newer is needed (macOS ships 3.2: brew install bash)" >&2
  exit 3
fi
# A failed request inside $(...) stops the script too.
shopt -s inherit_errexit

usage() {
  cat <<U
usage: scripts/servers-real.sh [--server-only] [-h|--help]

Builds Switchyard's Core and yard, and an image with OpenSSH (from a pinned Ubuntu). Then starts,
on a network without a way out, an sshd, a jump host, Core, and the computer of an agent, and
checks first, with plain ssh and the options yard uses, that the servers are what the other
checks rest on:
  - logins by password, keyboard-interactive, key and key with a passphrase; one wrong password
    is one failed login in sshd's log (two when the server offers both ways of asking)
  - a server whose key is unknown or swapped is asked for no login
  - ProxyJump works with KnownHostsCommand; LogLevel=ERROR hides the server's banner
and then, through Core and \`yard connect\`:
  - a new server shows the fingerprint \`ssh-keygen -lf\` shows and gets no login before it is
    accepted; after that the command's output and exit code come through, for each way of login
  - no password is in a command line or environment of the agent's computer, or in a file or
    log of Core
  - ten tries with a wrong password are one login; a swapped host key is no login
  - a removed server ends its connection within 20 seconds; 5 MB arrive as they were
  - a jump host is never given the password of the server behind it

  --server-only  only the first part: nothing of Switchyard is built or started

The containers, the network, the volume, the image's tag and the temporary folder are removed at
the end, also after a failure or Ctrl-C. Docker's build cache and the Ubuntu image stay. The
image and the two programs are fetched and built before the test; the test itself reaches
nothing outside.

Needs Linux with a glibc no newer than the image's (Ubuntu 26.04), Docker, jq and, unless
--server-only, cargo.

Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here, 130 interrupted.
U
}

server_only=""
case "${1:-}" in
  '') ;;
  -h|--help) usage; exit 0 ;;
  --server-only) server_only=1 ;;
  *) usage >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work=""
run_id=""
failures=0
# Made in make_passwords; `secrets` are every one of them, one a line.
secrets=""

# A reader that went away (`| tee` and Ctrl-C) must not stop the cleanup at its first line.
say() { echo "servers-real: $1" || true; }
pass() { say "PASS: $1"; }
fail() { say "FAIL: $1" >&2; failures=$((failures + 1)); }
die() { say "$1" >&2; exit "${2:-1}"; }
# What is printed of a log or an output never holds one of this run's passwords.
redacted() {
  if [[ -n $secrets ]]; then grep -avF -f <(printf '%s\n' "$secrets") || true; else cat; fi
}
# A check that nothing later can do without.
abort() {
  local name
  fail "$1"
  for name in core server; do
    [[ -n $run_id ]] || break
    docker container inspect "$run_id-$name" >/dev/null 2>&1 || continue
    say "the end of the log of $name:" >&2
    docker logs --tail 15 "$run_id-$name" 2>&1 | redacted >&2 || true
  done
  exit 1
}

# Run in a subshell, where the count of `fail` is lost: it returns 1 and the caller counts.
remove_docker() {
  local ids left
  ids="$(docker ps -aq --filter "label=sy-servers-run=$run_id")"
  # shellcheck disable=SC2086 # one argument for each container.
  [[ -z $ids ]] || docker rm -f -v $ids >/dev/null 2>&1 || true
  docker network rm "$run_id" >/dev/null 2>&1 || true # each may never have been made
  docker volume rm -f "$run_id" >/dev/null 2>&1 || true
  docker image rm "$run_id" >/dev/null 2>&1 || true
  if ! left="$(docker ps -a --format '{{.Names}}' --filter "label=sy-servers-run=$run_id" &&
    docker network ls --format '{{.Name}}' --filter "name=^$run_id\$" &&
    docker volume ls --format '{{.Name}}' --filter "name=^$run_id\$" &&
    docker image ls --format '{{.Repository}}' "$run_id")"; then
    fail "Docker did not say what is left of this run"
    return 1
  fi
  if [[ -n $left ]]; then
    fail "left in Docker: ${left//$'\n'/ }"
    return 1
  fi
  pass "no container, network, volume or image tag of this run is left"
}

cleanup() {
  local status=$?
  trap - EXIT
  # A second Ctrl-C, or a reader that is gone, must not leave half of it behind.
  trap '' INT TERM HUP PIPE
  if [[ -n $run_id ]]; then
    # In a process group of its own, so that a Ctrl-C at the terminal does not reach docker.
    set -m
    remove_docker </dev/null &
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
  local tool tools=(docker jq)
  [[ -n $server_only ]] || tools+=(cargo)
  [[ "$(uname -s)" == Linux ]] || die "needs Linux: the programs built here run in the containers" 3
  for tool in "${tools[@]}"; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
  docker info >/dev/null 2>&1 || die "Docker is not available" 3
}

# Built with nothing of the caller's environment but what cargo needs.
build_programs() {
  say "building Switchyard's Core and yard"
  local keep=(HOME="$HOME" PATH="$PATH" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-5}") name target
  for name in CARGO_HOME RUSTUP_HOME CARGO_TARGET_DIR; do
    [[ -z ${!name:-} ]] || keep+=("$name=${!name}")
  done
  (cd "$root" && env -i "${keep[@]}" cargo build -q -p switchyard-core -p yard) || abort "Core and yard did not build"
  target="${CARGO_TARGET_DIR:-$root/target}/debug"
  cp "$target/switchyard-core" "$target/yard" "$work/bin/"
  chmod 755 "$work/bin/"*
}

# ---- the containers -------------------------------------------------------------

# Commands in one of them. $agent has no Core; $core is Switchyard's.
in_agent() { docker exec -i "$run_id-agent" "$@"; }
in_core() { docker exec -i "$run_id-core" "$@"; }
in_server() { docker exec -i --user root "$run_id-server" "$@"; }
in_jumper() { docker exec -i --user root "$run_id-jumper" "$@"; }

# Made on the host, kept in variables of this shell and given to the containers on their
# standard input: in no argument here, and in no file but the ones the test is about.
make_passwords() {
  local name
  for name in pw kbd both hopw passphrase wrong; do
    printf -v "secret_$name" '%s' "$(head -c 18 /dev/urandom | base64 | tr '+/' 'xy')"
  done
  # shellcheck disable=SC2154 # set by the printf -v above.
  secrets="$(printf '%s\n' "$secret_pw" "$secret_kbd" "$secret_both" "$secret_hopw" "$secret_passphrase" "$secret_wrong")"
}

start_containers() {
  local name role label=(--label "sy-servers-run=$run_id")
  say "building the image"
  docker build -q "${label[@]}" -t "$run_id" "$root/scripts/servers-real" >/dev/null || abort "the image did not build"
  # --internal: no container can reach anything outside Docker.
  docker network create --internal "${label[@]}" "$run_id" >/dev/null || abort "no network"
  docker volume create "${label[@]}" "$run_id" >/dev/null || abort "no volume"
  local common=("${label[@]}" --network "$run_id")
  for name in server jumper; do
    role=""
    [[ $name != jumper ]] || role=jump
    # shellcheck disable=SC2086 # no argument for the server.
    docker run -d --name "$run_id-$name" "${common[@]}" --network-alias "$name" --user root "$run_id" \
      /opt/sy/server-start.sh start $role >/dev/null || abort "the $name did not start"
  done
  docker create --name "$run_id-agent" "${common[@]}" -v "$run_id:/run/sy" -e SWITCHYARD_SOCKET=/run/sy/core.sock \
    "$run_id" >/dev/null || abort "the agent's computer was not made"
  if [[ -z $server_only ]]; then
    docker create --name "$run_id-core" "${common[@]}" -v "$run_id:/run/sy" \
      --tmpfs /run/sy-secrets:mode=0700,uid=1000,gid=1000 \
      -e HOME=/home/tester -e PATH=/home/tester/bin:/usr/bin:/bin -e TERM=xterm-256color \
      -e XDG_RUNTIME_DIR=/home/tester/run -e DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent \
      -e SWITCHYARD_SOCKET=/run/sy/core.sock -e SWITCHYARD_DATA_DIR=/home/tester/data \
      -e SWITCHYARD_AGENT_SOCKET_DIR=/home/tester/agents -e SWITCHYARD_SECRET_STORE=secret-service \
      -e SWITCHYARD_CLAUDE=/home/tester/bin/fake-agent -e SWITCHYARD_CODEX=/bin/false \
      -e SY_SECRETS=/run/sy-secrets \
      "$run_id" /opt/sy/core-start.sh >/dev/null || abort "Core's computer was not made"
    # Copied, not mounted: ssh runs `yard` only when it belongs to root or its own user.
    docker cp "$work/bin/switchyard-core" "$run_id-core:/opt/sy/" >/dev/null
    docker cp "$work/bin/yard" "$run_id-core:/opt/sy/" >/dev/null
    docker cp "$work/bin/yard" "$run_id-agent:/opt/sy/" >/dev/null
  fi
  docker start "$run_id-agent" >/dev/null || abort "the agent's computer did not start"
  for name in server jumper; do
    wait_log "$name" 'Server listening on 0\.0\.0\.0' 1
  done
  # Without a default route there is no way out.
  if in_agent awk 'NR > 1 && $2 == "00000000" { found = 1 } END { exit !found }' /proc/net/route; then
    abort "the containers have a way out"
  fi
}

# Passwords for the server's and the jump host's users, keys for the agent's computer.
make_logins() {
  local user
  printf 'pw:%s\nkbd:%s\nboth:%s\n' "$secret_pw" "$secret_kbd" "$secret_both" | in_server chpasswd
  printf 'hopw:%s\n' "$secret_hopw" | in_jumper chpasswd
  in_agent bash -c 'set -eu; umask 077; mkdir -p /run/sy/keys ~/.ssh; cd /run/sy/keys
    ssh-keygen -q -t ed25519 -N "" -f id_key
    ssh-keygen -q -t ed25519 -N "" -f id_hop
    # The argument is seen for a moment in this container only, before anything is checked.
    IFS= read -r passphrase; ssh-keygen -q -t ed25519 -N "$passphrase" -f id_enc' <<<"$secret_passphrase"
  for user in key:id_key keyp:id_enc hop:id_hop; do
    local run=in_server
    [[ ${user%:*} != hop ]] || run=in_jumper
    # shellcheck disable=SC2016 # $1 is for the shell in the container.
    in_agent cat "/run/sy/keys/${user#*:}.pub" | $run sh -c 'install -d -m 700 -o "$1" -g "$1" "/home/$1/.ssh" &&
      cat >"/home/$1/.ssh/authorized_keys" && chown "$1:" "/home/$1/.ssh/authorized_keys"' sh "${user%:*}"
  done
  # The agent's own SSH configuration: a server behind a jump host that takes a key, and behind
  # one that asks for a password. The jump host's key is known, as the owner's would be.
  cat >"$work/ssh_config" <<C
Host behind
  HostName server
  ProxyJump hop@jumper
Host behind-asking
  HostName server
  ProxyJump hopw@jumper
Host jumper
  IdentityFile /run/sy/keys/id_hop
C
  { printf 'jumper '; in_jumper cut -d' ' -f1,2 /etc/ssh/sy/host.pub; } >"$work/known_hosts"
  write_ssh_home agent
}

write_ssh_home() { # agent|core
  local file
  for file in config:ssh_config known_hosts:known_hosts; do
    docker exec -i "$run_id-$1" sh -c "umask 077; mkdir -p ~/.ssh; cat >~/.ssh/${file%:*}" <"$work/${file#*:}"
  done
}

# ---- what sshd saw ----------------------------------------------------------------

log_lines() { docker logs "$run_id-$1" 2>&1 | grep -acE "$2" || true; } # container, pattern

wait_log() { # container, pattern, how often
  local deadline=$((SECONDS + 30))
  while (($(log_lines "$1" "$2") < $3)); do
    ((SECONDS < deadline)) || abort "the log of $1 did not show '$2'"
    sleep 0.2
  done
}

# A login is a password or key that was tried. `Failed none`, the question which ways there are,
# is not one.
any_login='(Accepted|Failed) (password|publickey|keyboard-interactive/pam) for '
failed_login='Failed (password|keyboard-interactive/pam) for '
# The counts are taken when sshd has had the time to write them.
logins() { sleep 1; log_lines "${1:-server}" "$any_login"; }
failed_logins() { sleep 1; log_lines "${1:-server}" "$failed_login"; }
password_logins() { sleep 1; log_lines "$1" '(Accepted|Failed) (password|keyboard-interactive/pam) for '; }

fingerprint() { in_server ssh-keygen -lf /etc/ssh/sy/host.pub | awk '{print $2}'; }

swap_host_key() { # swap|restore
  local listening
  listening="$(log_lines server 'Server listening on 0\.0\.0\.0')"
  in_server /opt/sy/server-start.sh "$1"
  wait_log server 'Server listening on 0\.0\.0\.0' $((listening + 1))
}

# ---- the servers alone, with plain ssh ---------------------------------------------

# In the agent's container: ssh with the options of docs/api.md, a helper for the password and
# one for the accepted key in place of `yard`.
write_proof() {
  in_agent sh -c 'umask 077; mkdir -p ~/proof; cat >~/proof/plain.sh' <<'P'
#!/bin/sh
# plain.sh password|key|keyp LOG_LEVEL USER ADDRESS COMMAND
p=/home/tester/proof
rm -f $p/asked $p/offered
how=$1 level=$2 user=$3 address=$4 command=$5
case $how in
  password) set -- -o PubkeyAuthentication=no -o PreferredAuthentications=password,keyboard-interactive ;;
  key) set -- -i /run/sy/keys/id_key -o IdentitiesOnly=yes -o PreferredAuthentications=publickey ;;
  keyp) set -- -i /run/sy/keys/id_enc -o IdentitiesOnly=yes -o PreferredAuthentications=publickey ;;
esac
SSH_ASKPASS=$p/askpass SSH_ASKPASS_REQUIRE=force exec timeout 60 ssh -T \
  -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/dev/null -o GlobalKnownHostsFile=/dev/null \
  -o "KnownHostsCommand=\"$p/known\" %H %t %K" -o UpdateHostKeys=no -o NumberOfPasswordPrompts=1 \
  -o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ClearAllForwardings=yes \
  -o ForwardAgent=no -o ForwardX11=no -o Tunnel=no -o ControlMaster=no -o ControlPath=none \
  -o PermitLocalCommand=no -o RemoteCommand=none -o LogLevel="$level" "$@" -l "$user" -- "$address" "$command"
P
  in_agent sh -c 'cd ~/proof
    cat >askpass <<A
#!/bin/sh
printf "%s\n" "\$1" >>/home/tester/proof/asked
[ -f /home/tester/proof/answer ] && cat /home/tester/proof/answer
A
    cat >known <<A
#!/bin/sh
printf "%s\n" "\$*" >>/home/tester/proof/offered
[ ! -f /home/tester/proof/accepted ] || printf "%s %s\n" "\$1" "\$(cat /home/tester/proof/accepted)"
A
    chmod 700 askpass known'
}

accept_in_proof() { in_server cut -d' ' -f1,2 /etc/ssh/sy/host.pub | in_agent sh -c 'cat >~/proof/accepted'; }

# The secret the helper will answer with (empty: it refuses), then plain.sh. Sets code, out, err, asked.
plain() { # secret, how, user, address, [command], [log level]
  if [[ -n $1 ]]; then
    printf '%s\n' "$1" | in_agent sh -c 'umask 077; cat >~/proof/answer'
  else
    in_agent rm -f /home/tester/proof/answer
  fi
  code=0
  out="$(in_agent sh /home/tester/proof/plain.sh "$2" "${6:-ERROR}" "$3" "$4" "${5:-echo ok; exit 7}" \
    </dev/null 2>"$work/err")" || code=$?
  err="$(redacted <"$work/err")"
  asked="$(in_agent sh -c 'cat ~/proof/asked 2>/dev/null || true')"
}

# The command ran: its output and exit code came through.
ran() { [[ $code -eq 7 && $out == ok ]]; }

# Each row is one login and no other.
proof_login() { # what, secret, how, user, the question, the line of sshd
  local before lines
  before="$(logins)"
  lines="$(log_lines server "$6")"
  plain "$2" "$3" "$4" server
  ran || abort "plain ssh, $1: exit $code: $err"
  [[ $asked == "$5" ]] || abort "plain ssh, $1: the helper was asked '$asked'"
  (($(logins) == before + 1 && $(log_lines server "$6") == lines + 1)) || abort "plain ssh, $1: not one login in sshd's log"
}

scenario_server_logins() {
  local before
  before="$(logins)"
  plain "$secret_pw" password pw server
  [[ $code -eq 255 && $err == *"Host key verification failed"* && -z $asked && -z $out ]] ||
    abort "plain ssh, a server whose key is unknown: exit $code, asked '$asked': $err"
  (($(logins) == before)) || abort "a server whose key is unknown was sent a login"
  in_agent grep -qF "$(in_server cut -d' ' -f2 /etc/ssh/sy/host.pub)" /home/tester/proof/offered ||
    abort "KnownHostsCommand was not given the key the server offers"
  pass "plain ssh: an unknown host key is offered to KnownHostsCommand and no login is sent"

  accept_in_proof
  proof_login "password" "$secret_pw" password pw "pw@server's password: " 'Accepted password for pw '
  proof_login "keyboard-interactive" "$secret_kbd" password kbd "(kbd@server) Password: " 'Accepted keyboard-interactive/pam for kbd '
  proof_login "key" "" key key "" 'Accepted publickey for key '
  proof_login "key with a passphrase" "$secret_passphrase" keyp keyp \
    "Enter passphrase for key '/run/sy/keys/id_enc': " 'Accepted publickey for keyp '
  pass "plain ssh: logins by password, keyboard-interactive, key and key with a passphrase, one line each in sshd's log"

  local user secret count
  for user in pw:1 kbd:1 both:2; do
    count="${user#*:}"
    user="${user%:*}"
    before="$(failed_logins)"
    plain "$secret_wrong" password "$user" server
    [[ $code -eq 255 && $err == *"Permission denied"* ]] || abort "plain ssh, a wrong password for $user: exit $code: $err"
    secret="$(failed_logins)"
    ((secret == before + count)) || abort "one ssh with a wrong password for $user is $((secret - before)) failed logins, not $count"
  done
  pass "plain ssh: a wrong password is one failed login, and two for a server that asks in both ways"
  before="$(logins)"
  plain "" password pw server
  [[ $code -eq 255 ]] && (($(logins) == before)) || abort "with a helper that refuses, a login was sent (exit $code)"
  pass "plain ssh: a helper that refuses sends no login"
}

scenario_server_swapped_key() {
  local before old
  old="$(fingerprint)"
  swap_host_key swap
  [[ $(fingerprint) != "$old" ]] || abort "the host key was not swapped"
  before="$(logins)"
  plain "$secret_pw" password pw server
  [[ $code -eq 255 && $err == *"IDENTIFICATION HAS CHANGED"* && -z $asked ]] ||
    abort "plain ssh, a swapped host key: exit $code, asked '$asked': $err"
  (($(logins) == before)) || abort "a server with a swapped key was sent a login"
  swap_host_key restore
  plain "$secret_pw" password pw server
  ran || abort "after the key was put back: exit $code: $err"
  pass "plain ssh: a swapped host key stops before any question or login"
}

# The two questions the design left open, and what follows from the first.
scenario_server_jump_and_banner() {
  local before jumper
  jumper="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$run_id-jumper")"
  plain "$secret_pw" password pw behind
  ran || abort "plain ssh through ProxyJump: exit $code: $err"
  [[ $(log_lines server "Accepted password for pw from ${jumper//./\\.} ") -eq 1 ]] ||
    abort "the login did not come from the jump host"
  in_agent grep -q '^server ssh-ed25519 ' /home/tester/proof/offered ||
    abort "through ProxyJump KnownHostsCommand was not asked for the key of the server"
  [[ $asked == "pw@server's password: " ]] || abort "through ProxyJump the helper was asked '$asked'"
  pass "plain ssh: ProxyJump works with KnownHostsCommand, which is asked for the server behind (by its HostName)"

  [[ $err != *"a banner of the test server"* ]] || abort "LogLevel=ERROR shows the banner: $err"
  plain "$secret_pw" password pw server true INFO
  [[ $err == *"a banner of the test server"* ]] || abort "the server sends no banner, so hiding it shows nothing"
  plain "$secret_pw" password pw server true
  [[ $code -eq 0 && $err != *"a banner of the test server"* ]] || abort "LogLevel=ERROR shows the banner: $err"
  pass "plain ssh: LogLevel=ERROR hides the server's banner, which LogLevel=INFO shows"

  # The jump host's ssh is started by ssh itself and has the same helper in its environment.
  before="$(failed_logins jumper)"
  plain "$secret_pw" password pw behind-asking
  [[ $asked == *"hopw@jumper's password: "* ]] && (($(failed_logins jumper) > before)) ||
    abort "the jump host's password question did not reach the helper: exit $code: $asked"
  pass "plain ssh: a jump host that asks for a password asks the same helper, so the helper must look at the question"
}

# Whether one of the lines on standard input is in a command line or environment of a process
# of the agent's computer. The lines are no argument of the search.
in_processes() {
  # -q: a match ends with 0 also when another of the files could not be read.
  in_agent sh -c 'grep -qsaF -f - /proc/[0-9]*/cmdline /proc/[0-9]*/environ'
}

scenario_server_tools() {
  # The search that the check of the passwords rests on finds what is there.
  docker exec -d -e SY_MARK=a-marker-in-the-environment "$run_id-agent" sleep 30
  sleep 1
  in_processes <<<a-marker-in-the-environment || abort "the search of /proc does not find an environment variable"
  if in_processes <<<a-marker-that-is-nowhere; then abort "the search of /proc finds what is not there"; fi

  head -c 5242880 /dev/urandom >"$work/bytes"
  plain "$secret_pw" password pw server true # leaves the helper's answer in place
  in_agent sh /home/tester/proof/plain.sh password ERROR pw server 'cat >bytes' <"$work/bytes" ||
    abort "5 MB did not reach the server"
  in_agent sh /home/tester/proof/plain.sh password ERROR pw server 'cat bytes' </dev/null >"$work/back" ||
    abort "5 MB did not come back"
  cmp -s "$work/bytes" "$work/back" || abort "5 MB are not the same after the way there and back"
  pass "plain ssh: 5 MB arrive unchanged both ways, and the search of /proc works"
  in_agent rm -rf /home/tester/proof
}

# ---- Switchyard -------------------------------------------------------------------

rpc_py='
import json, socket, sys
try:
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(60)
    s.connect("/run/sy/core.sock")
    params = json.loads(sys.stdin.read().strip() or "null")
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": 1, "method": sys.argv[1], "params": params}) + "\n").encode())
    answer = json.loads(s.makefile("rb").readline())
except (OSError, ValueError) as error:
    sys.exit("rpc " + sys.argv[1] + ": " + str(error))
if "error" in answer:
    print(answer["error"].get("code"))
    print("rpc " + sys.argv[1] + ": " + answer["error"].get("message", ""), file=sys.stderr)
    sys.exit(3)
print(json.dumps(answer["result"]))
'

# rpc METHOD, parameters on stdin (none: </dev/null): prints the result. A request that fails ends
# the run here, with a FAIL line and the end of the logs, wherever it was made.
rpc() {
  in_core python3 -I -c "$rpc_py" "$1" || abort "the request $1 to Core failed"
}

start_core() {
  local _
  docker start "$run_id-core" >/dev/null || abort "Core did not start"
  for _ in $(seq 1 100); do
    in_core test -S /run/sy/core.sock 2>/dev/null && break
    sleep 0.1
  done
  in_core test -S /run/sy/core.sock || abort "Core did not start"
  write_ssh_home core
}

session_state() { jq -n --arg id "$session" '{id:$id}' | rpc sessions.get | jq -r .state; }

# A session whose agent runs: its terminal is `yard run` on a pty in Core's container.
scenario_agent() {
  local state="" deadline=$((SECONDS + 60))
  rpc settings.save >/dev/null <<<'{"settings":{"check_for_updates":false}}'
  session="$(rpc sessions.create <<<'{"workspace":{"kind":"scratch"}}' | jq -re .id)" || abort "no agent was made"
  while ((SECONDS < deadline)) && [[ $(session_state) == preparing ]]; do sleep 0.3; done
  docker exec -d "$run_id-core" sh -c "sleep infinity | script -qfc '/opt/sy/yard run $session' /dev/null >/home/tester/terminal.log 2>&1"
  while ((SECONDS < deadline)); do
    state="$(session_state)"
    [[ $state == running || $state == waiting_on_me ]] && break
    sleep 0.3
  done
  [[ $state == running || $state == waiting_on_me ]] || abort "the agent does not run: its session is $state"
  pass "an agent runs in a Core of this tree, and its computer has no way out"
}

# The first check that needs Core to know of servers.
scenario_capability() {
  rpc system.ping </dev/null | jq -e '.capabilities | index("servers")' >/dev/null ||
    abort "this Core does not offer servers: system.ping has no capability servers"
}

# `yard` as the agent runs it.
agent_yard() {
  docker exec -i -e "SWITCHYARD_SESSION_ID=$session" "$run_id-agent" timeout 120 /opt/sy/yard "$@"
}

# `yard connect`, without input. Sets code, out, err.
connect() { # name, command
  code=0
  out="$(agent_yard connect "$1" -- "$2" </dev/null 2>"$work/err")" || code=$?
  err="$(redacted <"$work/err")"
}

servers_list() { jq -n --arg s "$session" '{session_id:$s}' | rpc servers.list; }
server_of() { servers_list | jq -c --arg n "$1" '.servers[] | select(.name == $n)'; } # name
server_id() { server_of "$1" | jq -re .id; }                                       # name

# Adds a server, or changes it when the name is there. The secret is on stdin, empty for none.
save_server() { # name, address, user, auth, [key file]
  local id
  id="$(servers_list | jq -r --arg n "$1" '.servers[] | select(.name == $n) | .id')"
  jq -Rs --arg s "$session" --arg id "$id" --arg n "$1" --arg a "$2" --arg u "$3" --arg how "$4" --arg k "${5:-}" \
    'rtrimstr("\n") as $secret
      | {session_id: $s, server: ({name: $n, protocol: "ssh", address: $a, user: $u, auth: $how}
          + (if $id == "" then {} else {id: $id} end) + (if $k == "" then {} else {key_file: $k} end))}
      + (if $secret == "" then {} else {secret: $secret} end)' |
    rpc servers.save >/dev/null
}

try_server() { jq -n --arg s "$session" --arg i "$(server_id "$1")" '{session_id:$s,id:$i}' | rpc servers.try >/dev/null; }

# The try of a new server: the fingerprint sshd's own key has, and no login.
offer_and_accept() { # name
  local before shown want
  before="$(logins)"
  try_server "$1"
  want="$(fingerprint)"
  shown="$(server_of "$1" | jq -r '.host_key.offered.fingerprint // empty')"
  [[ $shown == "$want" ]] || abort "$1 shows the fingerprint '$shown', ssh-keygen -lf shows $want"
  (($(logins) == before)) || abort "$1 was sent a login before its key was accepted"
  jq -n --arg s "$session" --arg i "$(server_id "$1")" --arg f "$shown" '{session_id:$s,id:$i,fingerprint:$f}' |
    rpc servers.accept_key >/dev/null
}

# What `servers.secret` answers to somebody who asks by hand: the error's code, or `given`.
secret_by_hand() { # name, user
  local answer code=0
  answer="$(jq -n --arg s "$session" --arg i "$(server_id "$1")" --arg p "$2@server's password: " \
    '{session_id:$s,id:$i,prompt:$p}' | in_core python3 -I -c "$rpc_py" servers.secret 2>/dev/null)" || code=$?
  case $code in
    0) echo given ;;
    3) echo "$answer" ;;
    *) abort "servers.secret was not asked" ;;
  esac
}

scenario_new_servers() {
  local before name
  save_server pw server pw password <<<"$secret_pw"
  save_server kbd server kbd password <<<"$secret_kbd"
  save_server key server key key_file /run/sy/keys/id_key </dev/null
  save_server keyp server keyp key_file /run/sy/keys/id_enc <<<"$secret_passphrase"

  # Before its key is accepted: no login, not by `yard connect` and not for one who asks by hand.
  before="$(logins)"
  try_server pw
  connect pw true
  [[ $code -eq 255 && $err == *"yard connect: "*"needs the user"* ]] ||
    abort "before its key is accepted, yard connect ends with $code: $err"
  [[ $(secret_by_hand pw pw) == -32004 ]] || abort "the password of a server with an unaccepted key was handed out"
  (($(logins) == before)) || abort "a login was sent before the key was accepted"
  for name in pw kbd key keyp; do offer_and_accept "$name"; done
  pass "a new server shows the fingerprint of ssh-keygen -lf, and gets no login before it is accepted"
}

scenario_logins() {
  local name had=$failures
  for name in pw kbd key keyp; do
    connect "$name" 'echo ok; exit 7'
    ran || fail "yard connect $name: exit $code, output '$out': $err"
    [[ $err != *"a banner of the test server"* ]] || fail "yard connect $name shows the server's banner"
  done
  ((failures > had)) || pass "yard connect gives output and exit code by password, keyboard-interactive, key and passphrase; no banner"
}

scenario_no_secret_anywhere() {
  local i running found=""
  connect pw true
  [[ $code -eq 0 ]] || abort "yard connect pw: exit $code: $err"
  agent_yard connect pw -- 'sleep 25' </dev/null >/dev/null 2>&1 &
  running=$!
  sleep 2
  for i in $(seq 1 20); do
    in_processes <<<'sleep 25' || abort "look $i: no connection is running to be looked at"
    if in_processes <<<"$secrets"; then found="a command line or environment of the agent's computer"; fi
  done
  wait "$running" || fail "the command that was looked at ended with $?"
  # Everything Core writes: its home with data folder and logs, and what it says.
  if in_core sh -c 'grep -rqsaF -D skip -f - /home/tester /run/sy' <<<"$secrets"; then found="a file of Core"; fi
  if docker logs "$run_id-core" 2>&1 | grep -aF -f <(printf '%s\n' "$secrets") >/dev/null; then found="Core's log"; fi
  # Else the two searches above would show nothing.
  in_core sh -c 'grep -rqsaF -f - /run/sy-secrets' <<<"$secrets" || abort "the key store holds no password"
  if [[ -n $found ]]; then
    fail "a password is in $found"
  else
    pass "no password in a command line or environment of the agent's computer (20 looks), or in a file or log of Core"
  fi
}

# Ten times `yard connect` with a wrong password: one login.
wrong_password() { # name, user
  local before after i
  save_server "$1" server "$2" password <<<"$secret_wrong"
  offer_and_accept "$1"
  before="$(failed_logins)"
  for i in $(seq 1 10); do
    connect "$1" true
    [[ $code -eq 255 && $err == *"yard connect: "* ]] || fail "$1, try $i with a wrong password: exit $code: $err"
  done
  after="$(failed_logins)"
  if ((after == before + 1)); then
    pass "ten tries of $1 with a wrong password are one failed login"
  else
    fail "ten tries of $1 with a wrong password are $((after - before)) failed logins, not one"
  fi
  [[ $(secret_by_hand "$1" "$2") == -32004 ]] || fail "after a refused login the password of $1 is still handed out"
}

scenario_wrong_password() {
  wrong_password wrong pw
  # A server that asks in both ways gets the same password twice from one ssh, unless something stops it.
  wrong_password wrong-both both
}

# Sets who logs in to the jump host of `behind-asking`, in both SSH configurations.
jump_of_behind_asking() { # hop|hopw
  sed -i "/^Host behind-asking\$/,/ProxyJump/s/ProxyJump .*/ProxyJump $1@jumper/" "$work/ssh_config"
  write_ssh_home agent
  write_ssh_home core
}

scenario_jump() {
  local before
  save_server behind behind pw password <<<"$secret_pw"
  offer_and_accept behind
  connect behind 'echo ok; exit 7'
  if ran && [[ $err != *"a banner of the test server"* ]]; then
    pass "yard connect works through ProxyJump of the agent's SSH configuration"
  else
    fail "yard connect through ProxyJump: exit $code: $err"
  fi
  # Its key is accepted while its jump host takes a key, and only then does the SSH configuration
  # name one that asks for a password: before that, nothing would be handed out anyway.
  jump_of_behind_asking hop
  save_server behind-asking behind-asking pw password <<<"$secret_pw"
  offer_and_accept behind-asking
  jump_of_behind_asking hopw
  before="$(password_logins jumper)"
  connect behind-asking true
  if (($(password_logins jumper) == before)); then
    pass "a jump host that asks for a password is not given the server's"
  else
    fail "a jump host was sent the password of the server behind it"
  fi
}

scenario_bytes() {
  agent_yard connect pw -- 'cat >bytes' <"$work/bytes" || abort "5 MB did not reach the server"
  agent_yard connect pw -- 'cat bytes' </dev/null >"$work/back" || abort "5 MB did not come back"
  if cmp -s "$work/bytes" "$work/back"; then
    pass "5 MB through yard connect arrive unchanged both ways"
  else
    fail "5 MB are not the same after the way there and back"
  fi
}

# Whether the server runs exactly `sleep 300`.
sleeping_on_server() {
  in_server sh -c 'for f in /proc/[0-9]*/cmdline; do
    [ "$(tr "\000" " " <"$f" 2>/dev/null)" = "sleep 300 " ] && exit 0
  done; exit 1'
}

scenario_removed() {
  local running started deadline
  save_server doomed server pw password <<<"$secret_pw"
  offer_and_accept doomed
  agent_yard connect doomed -- 'sleep 300' </dev/null >/dev/null 2>&1 &
  running=$!
  deadline=$((SECONDS + 30))
  until sleeping_on_server; do
    ((SECONDS < deadline)) || abort "the command did not start on the server"
    sleep 0.2
  done
  jq -n --arg s "$session" --arg i "$(server_id doomed)" '{session_id:$s,id:$i}' | rpc servers.remove >/dev/null
  started=$SECONDS
  while kill -0 "$running" 2>/dev/null && ((SECONDS - started <= 20)); do sleep 0.5; done
  if kill -0 "$running" 2>/dev/null; then
    fail "20 s after its server was removed, yard connect still runs"
    return
  fi
  local code=0
  wait "$running" || code=$?
  if [[ $code -eq 255 ]]; then
    pass "a removed server ended its connection within 20 s"
  else
    fail "the connection of a removed server ended with $code, not 255"
  fi
}

scenario_swapped_key() {
  local before state
  swap_host_key swap
  before="$(logins)"
  connect pw true
  [[ $code -eq 255 && $err == *"yard connect: "* ]] || fail "after the host key was swapped: exit $code: $err"
  [[ $(secret_by_hand pw pw) == -32004 ]] || fail "the password of a server with a changed key was handed out"
  state="$(server_of pw | jq -r .host_key.state)"
  if (($(logins) == before)) && [[ $state == changed ]]; then
    pass "a swapped host key: no login, and the list says changed"
  else
    fail "a swapped host key: $(($(logins) - before)) logins, host_key.state is $state"
  fi
  swap_host_key restore
}

main() {
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  trap 'exit 1' PIPE
  umask 077
  work="$(mktemp -d /tmp/sy-servers.XXXXXX)"
  mkdir "$work/bin"
  run_id="sy-servers-real-$(tr -d - </proc/sys/kernel/random/uuid | head -c 8)"
  [[ -n $server_only ]] || build_programs
  make_passwords
  start_containers
  make_logins

  write_proof
  scenario_server_logins
  scenario_server_swapped_key
  scenario_server_jump_and_banner
  scenario_server_tools
  [[ -z $server_only ]] || return 0

  start_core
  scenario_agent
  scenario_capability
  scenario_new_servers
  scenario_logins
  scenario_no_secret_anywhere
  scenario_wrong_password
  scenario_jump
  scenario_bytes
  scenario_removed
  scenario_swapped_key
}

main
