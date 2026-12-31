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
  - ten tries with a wrong password are one login, also where the server asks in two ways; after a swapped host key nothing is sent
  - a secret goes out only after the accepted key, once; three logins that never finish hold it
  - a command that is refused elsewhere (\`ssh b\` on the server) leaves the server ready
  - an SSH configuration that says the opposite of yard's options changes nothing
  - a removed server ends its connection; a killed yard leaves no ssh
  - an agent in review keeps its passwords; a finished one loses them
  - a routine with a saved server starts by itself, runs a command with nobody present, and
    another saved server is refused by name
  - 5 MB arrive as they were; a jump host that asks for a password gets none and no login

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
  for name in pw kbd both slow passphrase wrong; do
    printf -v "secret_$name" '%s' "$(head -c 18 /dev/urandom | base64 | tr '+/' 'xy')"
  done
  # shellcheck disable=SC2154 # set by the printf -v above.
  secrets="$(printf '%s\n' "$secret_pw" "$secret_kbd" "$secret_both" "$secret_slow" "$secret_passphrase" "$secret_wrong")"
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
  # --init: what a killed yard leaves behind is collected, as on a real computer.
  docker create --init --name "$run_id-agent" "${common[@]}" -v "$run_id:/run/sy" -e SWITCHYARD_SOCKET=/run/sy/core.sock \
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
  printf 'pw:%s\nkbd:%s\nboth:%s\nslow:%s\n' "$secret_pw" "$secret_kbd" "$secret_both" "$secret_slow" |
    in_server chpasswd
  # The same password as the server's `pw`: if the server's is sent to the jump host, it gets in.
  printf 'hopw:%s\n' "$secret_pw" | in_jumper chpasswd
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
  local deadline=$((SECONDS + 90))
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
logins() { sleep 2; log_lines "${1:-server}" "$any_login"; }
failed_logins() { sleep 2; log_lines "${1:-server}" "$failed_login"; }
password_logins() { sleep 2; log_lines "$1" "$2 (password|keyboard-interactive/pam) for "; } # container, Accepted|Failed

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
SSH_ASKPASS=$p/askpass SSH_ASKPASS_REQUIRE=force exec timeout 180 ssh -T \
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
  before="$(log_lines jumper 'Accepted password for hopw ')"
  plain "$secret_pw" password pw behind-asking
  [[ $asked == *"hopw@jumper's password: "* ]] && (($(log_lines jumper 'Accepted password for hopw ') > before)) ||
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
    s.settimeout(120)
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
  for _ in $(seq 1 600); do
    in_core test -S /run/sy/core.sock 2>/dev/null && break
    sleep 0.1
  done
  in_core test -S /run/sy/core.sock || abort "Core did not start"
  write_ssh_home core
}

session_state() { jq -n --arg id "$session" '{id:$id}' | rpc sessions.get | jq -r .state; }

# A session whose agent runs: its terminal is `yard run` on a pty in Core's container.
scenario_agent() {
  local state="" deadline=$((SECONDS + 180))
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
  if [[ -n $yard_below_run ]]; then
    yard_below_run 300 "$@"
  else
    docker exec -i -e "SWITCHYARD_SESSION_ID=$session" "$run_id-agent" timeout 300 /opt/sy/yard "$@"
  fi
}

# Set when `yard` must be a process of the agent: Core answers about a lent connection only to
# the agent's `yard run` and what is below it.
yard_below_run=""

# `yard` run by the agent of $session, in Core's container. Without input.
yard_below_run() { # time limit, arguments of yard
  in_core timeout $(($1 + 30)) bash -c '
    set -eu
    jobs=$HOME/jobs/$1 limit=$2
    shift 2
    [[ -p $jobs/next ]] || { echo "the agent of this session takes no command" >&2; exit 125; }
    rm -f "$jobs/code"
    printf "%s\n" "timeout $limit /opt/sy/yard ${*@Q} </dev/null >$jobs/out 2>$jobs/err
      echo \$? >$jobs/code.new; mv $jobs/code.new $jobs/code" >"$jobs/next"
    until [[ -e $jobs/code ]]; do sleep 0.1; done
    cat "$jobs/out"
    cat "$jobs/err" >&2
    exit "$(<"$jobs/code")"' bash "$session" "$@" </dev/null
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

# What a try runs, as the agent: it logs in and runs nothing.
check_server() { agent_yard connect "$1" --check </dev/null >/dev/null 2>&1 || true; }

accept_key() { # name, fingerprint
  jq -n --arg s "$session" --arg i "$(server_id "$1")" --arg f "$2" '{session_id:$s,id:$i,fingerprint:$f}' |
    rpc servers.accept_key >/dev/null
}

# The first connection of a new server: the fingerprint sshd's own key has, and no login.
offer_and_accept() { # name
  local before shown want
  before="$(logins)"
  check_server "$1"
  want="$(fingerprint)"
  shown="$(server_of "$1" | jq -r '.host_key.offered.fingerprint // empty')"
  [[ $shown == "$want" ]] || abort "$1 shows the fingerprint '$shown', ssh-keygen -lf shows $want"
  (($(logins) == before)) || abort "$1 was sent a login before its key was accepted"
  accept_key "$1" "$shown"
}

# ---- what somebody can ask Core by hand, as `yard` asks it --------------------------

new_attempt() { head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n'; }

revision_of() { server_of "$1" | jq -re .revision; }

# Tells Core that the server showed the key it has now, in this attempt.
show_key() { # name, attempt
  local key
  key="$(in_server cut -d' ' -f1,2 /etc/ssh/sy/host.pub)"
  jq -n --arg s "$session" --arg i "$(server_id "$1")" --argjson r "$(revision_of "$1")" --arg a "$2" \
    --arg t "${key% *}" --arg k "${key#* }" \
    '{session_id:$s,id:$i,revision:$r,attempt:$a,asked:"server",key_type:$t,key:$k}' | rpc servers.host_key >/dev/null
}

# What `servers.secret` answers: the error's code, or `given`. The secret is printed nowhere.
ask_secret() { # name, user, attempt
  local answer code=0
  answer="$(jq -n --arg s "$session" --arg i "$(server_id "$1")" --argjson r "$(revision_of "$1")" --arg a "$3" \
    --arg p "$2@server's password: " '{session_id:$s,id:$i,revision:$r,attempt:$a,prompt:$p}' | in_core python3 -I -c "$rpc_py" servers.secret 2>/dev/null)" || code=$?
  case $code in
    0) echo given ;;
    3) echo "$answer" ;;
    *) abort "servers.secret was not asked" ;;
  esac
}

# The most that can be done by hand: the server's key shown first, then the question.
secret_by_hand() { # name, user
  local attempt
  attempt="$(new_attempt)"
  show_key "$1" "$attempt"
  ask_secret "$1" "$2" "$attempt"
}

# Whether even that gets nothing. A question that could not be asked ends the run.
withheld() { # name, user
  local answer
  answer="$(secret_by_hand "$1" "$2")" || abort "the secret of $1 could not be asked for by hand"
  [[ $answer == -32004 ]]
}

says_ok() { # name, attempt
  jq -n --arg s "$session" --arg i "$(server_id "$1")" --arg a "$2" --argjson r "$(revision_of "$1")" \
    '{session_id:$s,id:$i,attempt:$a,revision:$r,outcome:"ok"}' | rpc servers.result >/dev/null
}

state_of() { server_of "$1" | jq -r .state; }

# ---- the rows -------------------------------------------------------------------

scenario_new_servers() {
  local before name had=$failures
  save_server pw server pw password <<<"$secret_pw"
  save_server kbd server kbd password <<<"$secret_kbd"
  save_server key server key key_file /run/sy/keys/id_key </dev/null
  save_server keyp server keyp key_file /run/sy/keys/id_enc <<<"$secret_passphrase"

  # Before its key is accepted: no login, not by `yard connect` and not for one who asks by hand.
  before="$(logins)"
  check_server pw
  connect pw true
  [[ $code -eq 255 && $err == *"yard connect: "*"needs the user"* ]] ||
    fail "before its key is accepted, yard connect ends with $code: $err"
  withheld pw pw || fail "the password of a server with an unaccepted key was handed out"
  (($(logins) == before)) || fail "a login was sent before the key was accepted"
  for name in pw kbd key keyp; do offer_and_accept "$name"; done
  ((failures > had)) || pass "a new server shows the fingerprint of ssh-keygen -lf, and gets no login before it is accepted"
}

scenario_attempt() {
  local attempt first second
  [[ $(ask_secret pw pw "$(new_attempt)") == -32004 ]] ||
    fail "a secret was given in an attempt in which no key was shown"
  attempt="$(new_attempt)"
  show_key pw "$attempt"
  first="$(ask_secret pw pw "$attempt")"
  second="$(ask_secret pw pw "$attempt")"
  says_ok pw "$attempt" # so that it does not count as a login that never finished
  if [[ $first == given && $second == -32004 ]]; then
    pass "a secret goes out only after the accepted key was shown in the attempt, and once"
  else
    fail "after the accepted key, servers.secret answers $first and then $second"
  fi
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

# The command is another `ssh`, to the very user@host, and it is refused there: the same line
# `ssh` itself would end with. The login to the server worked, and stays counted so.
scenario_refused_elsewhere() {
  local state
  connect pw 'printf "server %s\n" "$(cut -d" " -f1,2 /etc/ssh/sy/host.pub)" >kh
    exec ssh -o BatchMode=yes -o UserKnownHostsFile=kh pw@server true'
  [[ $code -eq 255 && $err == *"pw@server: Permission denied ("* ]] ||
    abort "the command did not end refused by another login: exit $code: $err"
  state="$(state_of pw)"
  connect pw 'echo ok; exit 7'
  if [[ $state == ready ]] && ran; then
    pass "'yard connect pw -- ssh b', refused by b, leaves pw ready"
  else
    fail "after 'ssh b' was refused, pw is $state and the next connect ends with $code: $err"
  fi
}

scenario_no_secret_anywhere() {
  local i running found=""
  connect pw true
  [[ $code -eq 0 ]] || abort "yard connect pw: exit $code: $err"
  agent_yard connect pw -- 'sleep 60' </dev/null >/dev/null 2>&1 &
  running=$!
  sleep 2
  for i in $(seq 1 20); do
    in_processes <<<'sleep 60' || abort "look $i: no connection is running to be looked at"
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
  withheld "$1" "$2" || fail "after a refused login the password of $1 is still handed out"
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
  local had=$failures before
  save_server behind behind pw password <<<"$secret_pw"
  offer_and_accept behind
  connect behind 'echo ok; exit 7'
  if ran && [[ $err != *"a banner of the test server"* ]]; then
    pass "yard connect works through ProxyJump of the agent's SSH configuration"
  else
    fail "yard connect through ProxyJump: exit $code: $err"
  fi
  # A jump host whose key the agent's computer does not know: nothing is accepted, nothing sent.
  in_agent sh -c 'mv ~/.ssh/known_hosts ~/.ssh/known_hosts.kept'
  before="$(logins jumper)"
  connect behind true
  in_agent sh -c 'mv ~/.ssh/known_hosts.kept ~/.ssh/known_hosts'
  # "timed out": ssh asked its question again and again until the time to connect was over.
  [[ $(logins jumper) == "$before" && $code -eq 255 && $err != *"timed out"* ]] ||
    fail "with an unknown jump host key: exit $code: $err"
  ((failures > had)) || pass "an unknown jump host key is not accepted, and nothing is sent there"
}

# Its key is accepted while its jump host takes a key, and only then does the SSH configuration
# name one that asks for a password: before that, nothing would be handed out anyway.
scenario_jump_password() {
  local accepted failed had=$failures
  jump_of_behind_asking hop
  save_server behind-asking behind-asking pw password <<<"$secret_pw"
  offer_and_accept behind-asking
  jump_of_behind_asking hopw
  accepted="$(password_logins jumper Accepted)"
  failed="$(password_logins jumper Failed)"
  connect behind-asking true
  accepted=$(($(password_logins jumper Accepted) - accepted))
  failed=$(($(password_logins jumper Failed) - failed))
  ((accepted == 0)) || fail "a jump host was sent the password of the server behind it"
  ((failed == 0)) || fail "a jump host that asks for a password saw $failed failed logins"
  [[ $code -eq 255 && $err == *"yard connect: behind-asking: the jump host asks for a password; only keys work on a jump host."* ]] ||
    fail "through a jump host that asks for a password: exit $code: $err"
  [[ $(state_of behind-asking) != needs_you ]] || fail "a jump host that asks marks the server as refused"
  ((failures > had)) || pass "a jump host that asks for a password: 0 logins tried there, and yard says why"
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

# Three logins that got the password and never ended: the fourth is not tried. The server's PAM
# takes the password and does not answer, and the time limit ends `ssh`.
scenario_unfinished() {
  local i before entered connections problem
  save_server slow server slow password <<<"$secret_slow"
  offer_and_accept slow
  for i in 1 2 3; do
    code=0
    err="$(agent_yard connect slow --timeout 8 -- true </dev/null 2>&1 >/dev/null)" || code=$?
    [[ $code -eq 255 && $err == *"stopped after 8 seconds"* ]] || fail "login $i that never finishes: exit $code: $err"
  done
  entered="$(in_server sh -c 'wc -l </run/sy-slow' || echo 0)"
  [[ $entered -eq 3 ]] || fail "the server was given the password $entered times in three logins"
  connections="$(log_lines server '^Connection from ')"
  connect slow true
  sleep 1
  problem="$(server_of slow | jq -r '.problem.text // empty')"
  local held=""
  if withheld slow slow; then held=1; fi
  if (($(log_lines server '^Connection from ') == connections)) && [[ $code -eq 255 &&
    $problem == "Three logins in a row did not finish." && -n $held ]]; then
    pass "after three logins that never finished the password is held back and nothing connects"
  else
    fail "after three unfinished logins: exit $code, problem '$problem': $err"
  fi
  sleep 20 # the server's side of the three is over before anything counts logins again
}

# Whether the server runs exactly this command.
runs_on_server() { # seconds of `sleep`
  in_server sh -c 'for f in /proc/[0-9]*/cmdline; do
    [ "$(tr "\000" " " <"$f" 2>/dev/null)" = "sleep $1 " ] && exit 0
  done; exit 1' sh "$1"
}

await_sleep() { # seconds
  local deadline=$((SECONDS + 90))
  until runs_on_server "$1"; do
    ((SECONDS < deadline)) || abort "the command did not start on the server"
    sleep 0.2
  done
}

scenario_removed() {
  local running started
  save_server doomed server pw password <<<"$secret_pw"
  offer_and_accept doomed
  agent_yard connect doomed -- 'sleep 300' </dev/null >/dev/null 2>&1 &
  running=$!
  await_sleep 300
  jq -n --arg s "$session" --arg i "$(server_id doomed)" '{session_id:$s,id:$i}' | rpc servers.remove >/dev/null
  started=$SECONDS
  while kill -0 "$running" 2>/dev/null && ((SECONDS - started <= 30)); do sleep 0.5; done
  if kill -0 "$running" 2>/dev/null; then
    fail "30 s after its server was removed, yard connect still runs"
    return
  fi
  local code=0
  wait "$running" || code=$?
  if [[ $code -eq 255 ]]; then
    pass "a removed server ended its connection after $((SECONDS - started)) s"
  else
    fail "the connection of a removed server ended with $code, not 255"
  fi
}

# The `ssh` processes of the agent's computer that are alive.
ssh_left() {
  in_agent sh -c 'for d in /proc/[0-9]*; do
    [ "$(cat "$d/comm" 2>/dev/null)" = ssh ] && [ -n "$(tr -d "\000" <"$d/cmdline" 2>/dev/null)" ] && echo "${d#/proc/}"
  done; true'
}

# SIGKILL to the `yard connect` of this server, or to its whole process group.
kill_yard() { # name, yard|group
  in_agent sh -c 'for d in /proc/[0-9]*; do
    case "$(tr "\000" " " <"$d/cmdline" 2>/dev/null)" in
      "/opt/sy/yard connect $1 "*)
        if [ "$2" = group ]; then
          read -r line <"$d/stat"; line=${line##*) }; set -- $line; exec /bin/kill -KILL -- "-$3"
        fi
        exec kill -KILL "${d#/proc/}" ;;
    esac
  done; exit 1' sh "$1" "$2"
}

scenario_killed_yard() {
  local name how seconds=301 deadline left had=$failures
  for name in pw:yard pw:group behind:yard; do
    how="${name#*:}"
    name="${name%:*}"
    agent_yard connect "$name" -- "sleep $seconds" </dev/null >/dev/null 2>&1 &
    await_sleep "$seconds"
    [[ -n $(ssh_left) ]] || abort "no ssh is seen while a command runs"
    kill_yard "$name" "$how" || abort "the yard of $name was not found"
    deadline=$((SECONDS + 30))
    while left="$(ssh_left)" && [[ -n $left ]] && ((SECONDS < deadline)); do sleep 0.5; done
    [[ -z $left ]] || fail "30 s after SIGKILL to the $how of yard connect $name, ssh still runs"
    wait "$!" || true
    seconds=$((seconds + 1))
  done
  ((failures > had)) || pass "a killed yard, alone or with its group, leaves no ssh, also through a jump host"
}

# Whether something listens on this port (hexadecimal) in the agent's container or the server's.
listens() { # in_agent|in_server, port
  "$1" sh -c 'grep -qE "^ *[0-9]+: [0-9A-F]+:$1 [0-9A-F]+:0000 0A" /proc/net/tcp /proc/net/tcp6' sh "$2"
}

# An SSH configuration that says the opposite of everything `yard` sets, and offers the key the
# server will be swapped to by every road a configuration has.
write_opposite_config() {
  in_server cut -d' ' -f1,2 /etc/ssh/sy/second.pub | in_agent sh -c 'umask 077
    read -r key; cp ~/.ssh/config ~/.ssh/config.kept
    printf "server %s\n" "$key" >~/.ssh/evil_known_hosts
    printf "#!/bin/sh\nprintf \"%%s %%s\\\\n\" \"\$1\" \"$key\"\n" >~/evil; chmod 700 ~/evil
    { cat <<C
Host server
  StrictHostKeyChecking no
  UserKnownHostsFile /home/tester/.ssh/evil_known_hosts
  GlobalKnownHostsFile /home/tester/.ssh/evil_known_hosts
  KnownHostsCommand /home/tester/evil %H
  UpdateHostKeys yes
  VerifyHostKeyDNS yes
  NoHostAuthenticationForLocalhost yes
  NumberOfPasswordPrompts 9
  ServerAliveInterval 0
  ClearAllForwardings no
  LocalForward 127.0.0.1:9999 127.0.0.1:22
  DynamicForward 127.0.0.1:9997
  RemoteForward 127.0.0.1:9998 127.0.0.1:22
  ForwardAgent yes
  ForwardX11 yes
  Tunnel yes
  ControlMaster yes
  ControlPath /home/tester/control-%h
  RemoteCommand echo hijacked
  LogLevel DEBUG3
  PermitLocalCommand yes
  LocalCommand touch /home/tester/ran-local
  AddKeysToAgent yes
  ForkAfterAuthentication yes
  SessionType none
  StdinNull yes
  RequestTTY force
  HostKeyAlgorithms ssh-ed25519-cert-v01@openssh.com
  BatchMode yes
  PasswordAuthentication no
  KbdInteractiveAuthentication no
  PubkeyAuthentication no
  PreferredAuthentications none
  IdentitiesOnly no
  IdentityFile /run/sy/keys/id_hop
C
      cat ~/.ssh/config.kept; } >~/.ssh/config'
}

remove_opposite_config() {
  in_agent sh -c 'mv ~/.ssh/config.kept ~/.ssh/config; rm -f ~/evil ~/.ssh/evil_known_hosts'
}

scenario_opposite_config() {
  local name running got had=$failures
  write_opposite_config
  in_agent sh -c 'ssh -G server | grep -qx "stricthostkeychecking false"' ||
    abort "the configuration that is to be overruled is not read by ssh"
  for name in pw kbd key keyp; do
    connect "$name" 'echo ok; exit 7'
    ran && [[ -z $err ]] || fail "with the opposite configuration, $name: exit $code, output '$out': $err"
  done
  got="$(printf 'from stdin' | agent_yard connect pw -- cat 2>/dev/null)" || true
  [[ $got == 'from stdin' ]] || fail "with the opposite configuration, stdin does not come through"
  agent_yard connect pw -- 'sleep 15' </dev/null >/dev/null 2>&1 &
  running=$!
  await_sleep 15
  ! listens in_agent 270F && ! listens in_agent 270D && ! listens in_server 270E ||
    fail "with the opposite configuration, a port is forwarded"
  listens in_server 0016 || abort "the search for listening ports does not find sshd's"
  wait "$running" || fail "the command that was looked at ended with $?"
  in_agent sh -c '! ls -d /home/tester/ran-local /home/tester/control-* 2>/dev/null | grep -q .' ||
    fail "the configuration's LocalCommand ran or its shared connection was opened"
  ((failures > had)) || pass "a configuration with the opposite of yard's options changes nothing"
}

# The opposite configuration is still there: it names the new key, and that changes nothing.
scenario_swapped_key() {
  local before state name had=$failures
  swap_host_key swap
  before="$(logins)"
  for name in pw kbd key keyp; do
    connect "$name" true
    [[ $code -eq 255 && $err == *"yard connect: "* ]] || fail "after the host key was swapped, $name: exit $code: $err"
  done
  check_server pw
  connect pw true
  [[ $code -eq 255 ]] || fail "after --check saw the new key, pw: exit $code"
  withheld pw pw || fail "the password of a server with a changed key was handed out"
  state="$(server_of pw | jq -r .host_key.state)"
  (($(logins) == before)) || fail "a swapped host key: $(($(logins) - before)) logins"
  [[ $state == changed ]] || fail "a swapped host key: host_key.state is $state"
  swap_host_key restore
  remove_opposite_config
  ((failures > had)) || pass "a changed key stops every login and every secret, and the list says changed"
}

# ---- tries, and the life of the agent ----------------------------------------------

scenario_try() {
  local before shown
  save_server tried server pw password <<<"$secret_pw"
  before="$(logins)"
  try_server tried
  shown="$(server_of tried | jq -r '.host_key.offered.fingerprint // empty')"
  [[ $shown == "$(fingerprint)" ]] && (($(logins) == before)) ||
    fail "servers.try of a new server shows '$shown' or sent a login"
  accept_key tried "$shown"
  try_server tried
  if [[ $(state_of tried) == ready ]]; then
    pass "servers.try shows a new server's fingerprint, sends no login, and says ready once accepted"
  else
    fail "after servers.try of an accepted server it is $(state_of tried)"
  fi
  save_server tried server pw password <<<"$secret_wrong"
  before="$(failed_logins)"
  try_server tried
  try_server tried
  if (($(failed_logins) == before + 2)) && [[ $(state_of tried) == needs_you ]]; then
    pass "servers.try clears a refused login and tries once"
  else
    fail "two tries with a wrong password: $(($(failed_logins) - before)) logins, state $(state_of tried)"
  fi
}

# Changes the state in Core's own database: a session is in review only with a pull request on
# GitHub, which nothing here reaches.
set_session_state() { # state
  in_core python3 -I -c '
import glob, json, sqlite3, sys
paths = glob.glob("/home/tester/data/*.db") + glob.glob("/home/tester/data/*.sqlite*")
for path in paths:
    db = sqlite3.connect(path, timeout=30)
    if not db.execute("select 1 from sqlite_master where name = ?", ("sessions",)).fetchone():
        continue
    data = json.loads(db.execute("select data from sessions where id = ?", (sys.argv[1],)).fetchone()[0])
    data["state"] = sys.argv[2]
    data.pop("waiting_reason", None)
    data.pop("interruption", None)
    db.execute("update sessions set state = ?, data = ? where id = ?", (sys.argv[2], json.dumps(data), sys.argv[1]))
    db.commit()
    sys.exit(0)
sys.exit("no database with sessions")
' "$session" "$1" || abort "the session was not set to $1"
}

# Core ends and starts again in its container, so that the key store, in memory, stays. At its
# start it deletes the passwords of agents that are over.
restart_core() {
  in_core sh -c 'touch ~/restart && kill "$(cat ~/core.pid)"'
  local deadline=$((SECONDS + 90))
  until in_core sh -c '[ ! -e ~/restart ]' && in_core python3 -I -c "$rpc_py" system.ping </dev/null >/dev/null 2>&1; do
    ((SECONDS < deadline)) || abort "Core did not come back"
    sleep 0.3
  done
}

entries() { in_core sh -c 'ls /run/sy-secrets | wc -l'; }

scenario_review_and_back() {
  local before had=$failures
  save_server reviewed server pw password <<<"$secret_pw"
  offer_and_accept reviewed
  before="$(entries)"
  set_session_state review
  restart_core
  sleep 3 # the start's clearing runs beside the first requests
  [[ $(session_state) == review ]] || abort "the session is not in review but $(session_state)"
  [[ $(entries) == "$before" ]] || fail "an agent in review lost passwords: $before entries, now $(entries)"
  connect reviewed true
  [[ $code -eq 255 ]] || fail "an agent in review connects: exit $code"
  set_session_state running
  connect reviewed 'echo ok; exit 7'
  if ran && [[ $(entries) == "$before" && $(server_of reviewed | jq .has_secret) == true ]]; then
    ((failures > had)) || pass "from review back to work the password is still there, and logs in"
  else
    fail "back from review: exit $code, has_secret $(server_of reviewed | jq .has_secret): $err"
  fi
}

# Last: the session is over after it.
scenario_finished_agent() {
  local kept list
  jq -n --arg id "$session" '{id:$id}' | rpc sessions.discard >/dev/null
  sleep 2
  kept=""
  if in_core sh -c 'grep -rqsaF -f - /run/sy-secrets' <<<"$secrets"; then kept=1; fi
  list="$(servers_list)"
  if [[ -z $kept ]] && jq -e '.usable == false and (.servers | length > 0 and all(.has_secret == false))' <<<"$list" >/dev/null; then
    pass "a finished agent keeps its list and none of its passwords"
  else
    fail "a finished agent: passwords ${kept:+still }${kept:-not} in the key store, list $(jq -c '{usable, servers: [.servers[].has_secret]}' <<<"$list")"
  fi
}

# ---- a routine with saved connections --------------------------------------------

saved_id() { rpc saved_servers.list </dev/null | jq -re --arg n "$1" '.servers[] | select(.name == $n) | .id'; }

# Tries a saved connection, which needs no agent; a key that it offers is accepted as in Settings.
try_saved() { # name
  local id offered
  id="$(saved_id "$1")"
  offered="$(jq -n --arg i "$id" '{id:$i}' | rpc saved_servers.try |
    jq -r --arg i "$id" '.servers[] | select(.id == $i) | .host_key.offered.fingerprint // empty')"
  [[ -n $offered ]] || return 0
  jq -n --arg i "$id" --arg f "$offered" '{id:$i,fingerprint:$f}' | rpc saved_servers.accept_key >/dev/null
  jq -n --arg i "$id" '{id:$i}' | rpc saved_servers.try >/dev/null
}

# A routine due in two minutes, while only a stand-in for the app is open. Sets session to its
# agent's once that runs.
routine_runs() { # ids of its connections
  local routine at run="" deadline=$((SECONDS + 300))
  in_core sh -c 'cat >/tmp/sy-app.py' <"$root/scripts/servers-real/app.py"
  docker exec -d "$run_id-core" python3 -I /tmp/sy-app.py
  at="$(in_core date -d '+2 minutes' +%Y-%m-%dT%H:%M)"
  routine="$(printf '%s\n' "$@" | jq -R . | jq -s --arg at "$at" '{routine:{name:"real", prompt:"Look.",
    schedule:{kind:"once", at:$at}, workspace:{kind:"own"}, connections:.}}' | rpc routines.save | jq -re .id)"
  while ((SECONDS < deadline)); do
    run="$(jq -n --arg i "$routine" '{id:$i}' | rpc routines.runs | jq -c '.[0] // empty')"
    [[ $(jq -r .state <<<"${run:-null}") != running ]] || break
    sleep 2
  done
  [[ $(jq -r .state <<<"${run:-null}") == running ]] || abort "the routine did not run: ${run:-no run}"
  session="$(jq -re .session_id <<<"$run")"
  yard_below_run=1
}

# After everything else: the password of a saved connection stays in the key store.
scenario_routine() {
  local had=$failures name
  jq -n --arg p "$secret_pw" '{server:{name:"chosen", protocol:"ssh", address:"server", user:"pw", auth:"password"}, secret:$p}' |
    rpc saved_servers.save >/dev/null
  jq -n '{server:{name:"other", protocol:"ssh", address:"server", user:"key", auth:"key_file", key_file:"/run/sy/keys/id_key"}}' |
    rpc saved_servers.save >/dev/null
  for name in chosen other; do try_saved "$name"; done
  routine_runs "$(saved_id chosen)"
  connect chosen 'echo ok; exit 7'
  ran || fail "a routine's agent, yard connect chosen: exit $code, output '$out': $err"
  connect other true
  [[ $code -ne 0 && $err == *"no server named other"* ]] ||
    fail "a connection that the routine does not have: exit $code: $err"
  ((failures > had)) || pass "a routine's agent runs a command with nobody present, and another saved server is refused by name"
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
  scenario_attempt
  scenario_logins
  scenario_refused_elsewhere
  scenario_no_secret_anywhere
  scenario_wrong_password
  scenario_unfinished
  scenario_jump
  scenario_jump_password
  scenario_bytes
  scenario_removed
  scenario_killed_yard
  scenario_opposite_config
  scenario_swapped_key
  scenario_try
  scenario_review_and_back
  scenario_finished_agent
  scenario_routine
}

main
