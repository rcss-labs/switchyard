#!/usr/bin/env bash
# Switchyard's read-only database login against real databases: PostgreSQL (the newest and 14)
# and MongoDB; alone, and then as an agent reads them with `yard query` through a Core of this
# tree, also through an sshd and from a host with a Runner. Every part is a container on a Docker network without a way out; the passwords
# and certificates are made for the run and die with the containers.
# Switchyard is a Core of this tree in a container, with a home, data folder, socket and key store
# of its own. Nothing of a Switchyard that is running here, nothing of the caller's ~/.ssh or
# ~/.aws, and no AWS account is read or reached: `aws` is a stand-in.
# Every `scenario_*` function prints PASS or FAIL lines.
set -euo pipefail
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404)); then
  echo "databases-real: bash 4.4 or newer is needed (macOS ships 3.2: brew install bash)" >&2
  exit 3
fi
# A failed command inside $(...) stops the script too.
shopt -s inherit_errexit

postgres14_image=postgres:14.25-alpine3.24@sha256:e7d9e6aac7fe3232f7661da103aebc0ce38b04105b46af5e9edd5ef6bc343f20

usage() {
  cat <<U
usage: scripts/databases-real.sh [--databases-only] [-h|--help]

Starts, on a network without a way out, PostgreSQL 19 and 14 and a MongoDB replica set of one,
each with TLS and access control, and checks with their own psql and mongosh what the design of
the read-only database login rests on:
  - two statements are not one, and Execute with a row count stops there
  - inside BEGIN READ ONLY, after a SELECT 1, a login that may write writes nothing
  - what a read-only transaction does not hold: programs of a superuser, table locks,
    a statement that catches the end of its own time limit
  - with MAINTAIN, ANALYZE writes read only; only pg_terminate_backend ends such a statement
  - the schema public of PostgreSQL 14, and a role reached only by SET ROLE
  - MongoDB: what the role read holds and is refused, and what connectionStatus shows

and then, through Core and \`yard query\` (Switchyard's Core, yard and Runner are built for it):
  - a login that can only read gets rows; one that can write is refused, with its findings, and
    no statement of it reaches the database
  - what is no reading statement, the limits of rows, time and size, hidden columns, the output
  - the four ways of a certificate: in every failing case no login reaches the database
  - through an sshd; the password nowhere but in the key store; the stand-in \`aws\`; a host
  - a routine with a saved database and a saved server starts by itself, runs a query and a
    command with nobody present, and a third connection is refused by name

  --databases-only  only the databases alone: nothing of Switchyard is built or started

The containers, the network, the images' tags and the temporary folder are removed at the end,
also after a failure or Ctrl-C. Docker's build cache and the pinned images stay. The images are
fetched and built before the test; the test itself reaches nothing outside.

Needs Linux with a glibc no newer than the image of scripts/servers-real (Ubuntu 26.04), Docker,
openssl and, unless --databases-only, jq and cargo.
SY_BUILD_WRAPPER, when set, is a command in front of each build (not of the scenarios).

Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here, 130 interrupted.
U
}

databases_only=""
case "${1:-}" in
  '') ;;
  -h|--help) usage; exit 0 ;;
  --databases-only) databases_only=1 ;;
  *) usage >&2; exit 2 ;;
esac
[[ $# -le 1 ]] || { usage >&2; exit 2; }

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work=""
run_id=""
failures=0
passes=0
# Made in make_passwords; `secrets` are every one of them, one a line.
secrets=""
# Logins of the part through Core, beside reader, writer and sleeper.
extra_logins=(columns sequencer maintainer keeper signaller maker md5user clearuser slow tokenuser)

# Every build goes through $SY_BUILD_WRAPPER when it is set: a command that runs its arguments, such
# as one that waits for a free place on a shared computer. It holds nothing while the scenarios run.
build() { ${SY_BUILD_WRAPPER:+"$SY_BUILD_WRAPPER"} "$@"; }

# A reader that went away (`| tee` and Ctrl-C) must not stop the cleanup at its first line.
say() { echo "databases-real: $1" || true; }
pass() { say "PASS: $1"; passes=$((passes + 1)); }
# A failure is also written to a file of the run: one made in a `$(...)` does not reach this count.
fail() {
  say "FAIL: $1" >&2
  failures=$((failures + 1))
  [[ -z $work ]] || printf '%s\n' "${1//$'\n'/ }" >>"$work/failed"
}
die() { say "$1" >&2; exit "${2:-1}"; }
# What is printed of a log or an output never holds one of this run's passwords.
redacted() {
  if [[ -n $secrets ]]; then grep -avF -f <(printf '%s\n' "$secrets") || true; else cat; fi
}
# A check that nothing later can do without.
abort() {
  local name
  fail "$1"
  for name in core postgres postgres14 mongo; do
    [[ -n $run_id ]] || break
    docker container inspect "$run_id-$name" >/dev/null 2>&1 || continue
    say "the end of the log of $name:" >&2
    docker logs --tail 15 "$run_id-$name" 2>&1 | redacted >&2 || true
  done
  exit 1
}

# Run in a subshell, where the count of `fail` is lost: it returns 1 and the caller counts.
remove_docker() {
  local ids left name
  ids="$(docker ps -aq --filter "label=sy-database-run=$run_id")"
  # shellcheck disable=SC2086 # one argument for each container.
  [[ -z $ids ]] || docker rm -f -v $ids >/dev/null 2>&1 || true
  docker network rm "$run_id" >/dev/null 2>&1 || true # each may never have been made
  docker volume rm -f "$run_id" >/dev/null 2>&1 || true
  for name in postgres postgres14 mongo servers; do docker image rm "$run_id-$name" >/dev/null 2>&1 || true; done
  if ! left="$(docker ps -a --format '{{.Names}}' --filter "label=sy-database-run=$run_id" &&
    docker network ls --format '{{.Name}}' --filter "name=^$run_id\$" &&
    docker volume ls --format '{{.Name}}' --filter "name=^$run_id\$" &&
    docker image ls --format '{{.Repository}}' --filter "reference=$run_id-*")"; then
    fail "Docker did not say what is left of this run"
    return 1
  fi
  if [[ -n $left ]]; then
    fail "left in Docker: ${left//$'\n'/ }"
    return 1
  fi
  say "PASS: no container, network, volume or image tag of this run is left"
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
    if wait "$!"; then passes=$((passes + 1)); else failures=$((failures + 1)); fi
    set +m
  fi
  # The failures made in subshells count too.
  if [[ -n $work && -f $work/failed ]]; then failures=$(($(wc -l <"$work/failed"))); fi
  if [[ -n $work ]] && ! rm -rf "$work"; then
    fail "$work could not be removed"
  fi
  [[ $status -ne 0 && $status -ne 3 && $status -ne 130 ]] && status=1
  [[ $failures -gt 0 && $status -eq 0 ]] && status=1
  say "$passes passed, $failures failed"
  if [[ $status -eq 0 ]]; then say "all checks passed"; else say "failed (exit $status)" >&2; fi
  exit "$status"
}

require_tools() {
  local tool tools=(docker openssl)
  [[ -n $databases_only ]] || tools+=(jq cargo)
  [[ "$(uname -s)" == Linux ]] || die "needs Linux: the programs built here run in the containers" 3
  for tool in "${tools[@]}"; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
  docker info >/dev/null 2>&1 || die "Docker is not available" 3
}

# ---- the containers -------------------------------------------------------------

# Made on the host, kept in variables of this shell and given to the containers in files or on
# their standard input: in no argument and no environment.
make_passwords() {
  local name
  secrets=""
  for name in admin reader writer sleeper "${extra_logins[@]}" token wrong; do
    printf -v "secret_$name" '%s' "$(head -c 18 /dev/urandom | base64 | tr '+/' 'xy')"
    local made="secret_$name"
    secrets+="${secrets:+$'\n'}${!made}"
  done
  # What Core presents to the Runner of the host. Core keeps it, so it is not among `secrets`,
  # which the checks expect to find nowhere.
  secret_link="$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
}

wait_healthy() { # name
  local deadline=$((SECONDS + 120))
  until [[ $(docker inspect -f '{{.State.Health.Status}}' "$run_id-$1") == healthy ]]; do
    ((SECONDS < deadline)) || abort "$1 did not become ready"
    [[ $(docker inspect -f '{{.State.Running}}' "$run_id-$1") == true ]] || abort "$1 ended"
    sleep 0.5
  done
}

# The files of one server's certificate, copied into its container before it starts.
give_certs() { # container name, certificate, authority
  local folder="$work/give-$1"
  mkdir "$folder"
  cp "$work/certs/$3.crt" "$folder/ca.pem"
  if [[ $1 == mongo* ]]; then
    cat "$work/certs/$2.crt" "$work/certs/$2.key" >"$folder/server.pem"
    cp "$work/certs/keyfile" "$folder/"
  else
    cp "$work/certs/$2.crt" "$folder/server.crt"
    cp "$work/certs/$2.key" "$folder/server.key"
  fi
  chmod 755 "$folder"
  chmod 644 "$folder/ca.pem"
  docker cp "$folder/." "$run_id-$1:/certs/" >/dev/null || abort "$1 got no certificate"
}

start_containers() {
  local name label=(--label "sy-database-run=$run_id")
  say "making certificates and building the images"
  mkdir "$work/certs"
  "$root/scripts/databases-real/make-certs.sh" "$work/certs" || abort "no certificates"
  build docker build -q "${label[@]}" -t "$run_id-postgres" -f "$root/scripts/databases-real/Dockerfile.postgres" \
    "$root/scripts/databases-real" >/dev/null || abort "the image of PostgreSQL did not build"
  build docker build -q "${label[@]}" -t "$run_id-postgres14" --build-arg "IMAGE=$postgres14_image" \
    -f "$root/scripts/databases-real/Dockerfile.postgres" "$root/scripts/databases-real" >/dev/null ||
    abort "the image of PostgreSQL 14 did not build"
  build docker build -q "${label[@]}" -t "$run_id-mongo" -f "$root/scripts/databases-real/Dockerfile.mongo" \
    "$root/scripts/databases-real" >/dev/null || abort "the image of MongoDB did not build"
  # --internal: no container can reach anything outside Docker.
  docker network create --internal "${label[@]}" "$run_id" >/dev/null || abort "no network"
  local common=("${label[@]}" --network "$run_id")

  # The data lives in memory: the images would else make volumes of their own.
  for name in postgres:/var/lib/postgresql postgres14:/var/lib/postgresql/data; do
    docker create --name "$run_id-${name%:*}" "${common[@]}" --network-alias "${name%:*}" --tmpfs "${name#*:}" \
      -e POSTGRES_PASSWORD_FILE=/run/sy/admin-password "$run_id-${name%:*}" >/dev/null || abort "${name%:*} was not made"
  done
  docker create --name "$run_id-mongo" "${common[@]}" --network-alias mongo --tmpfs /data/db --tmpfs /data/configdb \
    "$run_id-mongo" >/dev/null || abort "mongo was not made"
  give_certs postgres postgres ca-rsa
  give_certs postgres14 postgres14 ca-p384
  give_certs mongo mongo ca-rsa
  printf '%s\n' "$secret_admin" >"$work/admin-password"
  chmod 644 "$work/admin-password" # the folder around it is this user's alone
  for name in postgres postgres14; do
    docker cp "$work/admin-password" "$run_id-$name:/run/sy/admin-password" >/dev/null || abort "$name got no password"
  done
  for name in postgres postgres14 mongo; do
    docker start "$run_id-$name" >/dev/null || abort "$name did not start"
  done
  for name in postgres postgres14 mongo; do wait_healthy "$name"; done
  # Without a default route there is no way out.
  if docker exec "$run_id-postgres" awk 'NR > 1 && $2 == "00000000" { found = 1 } END { exit !found }' /proc/net/route; then
    abort "the containers have a way out"
  fi
}

# ---- PostgreSQL -----------------------------------------------------------------

# The superuser, on the server's own socket.
admin_sql() { # server, database; SQL on stdin
  docker exec -i "$run_id-$1" psql -X -q -v ON_ERROR_STOP=1 -At -U postgres -d "$2"
}

make_postgres() { # server
  local name
  admin_sql "$1" postgres <"$root/scripts/databases-real/postgres-init.sql" >/dev/null || abort "$1 has no data"
  for name in reader writer sleeper; do
    local secret="secret_$name"
    # Not in the server's log, which the checks read and print.
    printf "SET log_statement = 'none';\nALTER ROLE %s PASSWORD '%s';\n" "$name" "${!secret}" |
      admin_sql "$1" shop >/dev/null || abort "$name of $1 got no password"
  done
}

# psql of the newest, over TCP with verified TLS, also to 14: it has `\bind`, the extended protocol.
write_passfile() {
  local server name secret
  for server in postgres:ca-rsa postgres14:ca-p384; do
    for name in reader writer sleeper; do
      secret="secret_$name"
      printf '%s:5432:shop:%s:%s\n' "${server%:*}" "$name" "${!secret}"
    done
  done | docker exec -i --user postgres "$run_id-postgres" sh -c 'umask 077; cat >/tmp/pgpass'
  cp "$work/certs/ca-p384.crt" "$work/ca-p384.pem"
  chmod 644 "$work/ca-p384.pem" # the folder around it is this user's alone
  docker cp "$work/ca-p384.pem" "$run_id-postgres:/certs/ca-p384.pem" >/dev/null || abort "psql got no authority"
}

# Runs the SQL on stdin as this login. Sets code, out (rows and errors, the errors by SQLSTATE).
sql() { # server, login
  local ca=ca.pem
  [[ $1 != postgres14 ]] || ca=ca-p384.pem
  code=0
  out="$(docker exec -i --user postgres -e PGPASSFILE=/tmp/pgpass "$run_id-postgres" \
    psql -X -q -At -v VERBOSITY=sqlstate \
    "host=$1 user=$2 dbname=shop sslmode=verify-full sslrootcert=/certs/$ca connect_timeout=10" 2>&1 | redacted)" || code=$?
}

# As `yard` will run a statement: our BEGIN READ ONLY, our SELECT 1, the agent's text through the
# extended protocol, ROLLBACK, and the end of the connection.
read_only() { # server, login, statement, [settings before the transaction]
  sql "$1" "$2" <<S
${4:-}
BEGIN READ ONLY;
SELECT 1 AS ours \\g /dev/null
$3 \\bind \\g
ROLLBACK;
S
}

# What can change: rows, the sequence, the tables of the schema public.
state_of_shop() { # server
  admin_sql "$1" shop <<'S'
SELECT count(*), coalesce(sum(length(state)), 0) FROM orders;
SELECT last_value, is_called FROM order_numbers;
SELECT coalesce(string_agg(relname, ',' ORDER BY relname), '') FROM pg_class WHERE relnamespace = 'public'::regnamespace;
S
}

# The statement must be fine for this login where it may write (else its refusal shows
# nothing), be refused inside the read-only transaction with this SQLSTATE, and change nothing.
refused() { # server, what, SQLSTATE, statement, [login]
  local before login=${5:-writer}
  sql "$1" "$login" <<<"BEGIN; $4; ROLLBACK;"
  if [[ $out == *ERROR:* ]]; then
    fail "$1: $2 fails also where it may write: $out"
    return
  fi
  before="$(state_of_shop "$1")"
  read_only "$1" "$login" "$4"
  if [[ $out == *"ERROR:  $3"* && $(state_of_shop "$1") == "$before" ]]; then
    pass "$1: $2 is refused ($3) and nothing changed"
  else
    fail "$1: $2, read only: exit $code: $out"
  fi
}

# EXPLAIN ANALYZE of CREATE TABLE AS is no refused statement: it makes the table inside the
# read-only transaction, and only the ROLLBACK takes it back. It passes yard's first word.
explain_creates() { # server
  local s=$1 before there="SELECT count(*) FROM pg_class WHERE relname = 'made_by_explain'"
  before="$(state_of_shop "$s")"
  read_only "$s" writer "EXPLAIN ANALYZE CREATE TABLE made_by_explain AS SELECT 1 AS n"
  [[ $code -eq 0 && $out != *ERROR:* && $(state_of_shop "$s") == "$before" ]] &&
    pass "$s: DOES NOT HOLD: EXPLAIN ANALYZE CREATE TABLE AS runs read only; our ROLLBACK takes the table back" ||
    fail "$s: EXPLAIN ANALYZE CREATE TABLE AS, rolled back: exit $code: $out"
  sql "$s" writer <<<"BEGIN READ ONLY; SELECT 1 \\g /dev/null
EXPLAIN ANALYZE CREATE TABLE made_by_explain AS SELECT 1 AS n \\bind \\g
COMMIT;"
  [[ $(admin_sql "$s" shop <<<"$there") == 1 ]] &&
    pass "$s: DOES NOT HOLD: had it been committed, the table would be there" ||
    pass "$s: after a COMMIT too there is no table"
  admin_sql "$s" shop <<<"DROP TABLE IF EXISTS made_by_explain;" >/dev/null
}

scenario_read_only() { # server
  local s=$1
  read_only "$s" reader "SELECT count(*) FROM orders WHERE state = 'stuck'"
  [[ $out == 1000 ]] && pass "$s: a login that can only read gets its rows over verified TLS" ||
    fail "$s: the reading login: exit $code: $out"
  sql "$s" reader <<<"DELETE FROM orders;"
  [[ $out == *"ERROR:  42501"* ]] && pass "$s: the reading login cannot write also outside yard's transaction (42501)" ||
    fail "$s: the reading login may write: $out"

  refused "$s" "INSERT" 25006 "INSERT INTO orders VALUES (0, 'x', NULL)"
  refused "$s" "UPDATE" 25006 "UPDATE orders SET state = 'x'"
  refused "$s" "DELETE" 25006 "DELETE FROM orders"
  refused "$s" "TRUNCATE" 25006 "TRUNCATE orders"
  refused "$s" "DDL (CREATE TABLE)" 25006 "CREATE TABLE extra (n int)"
  refused "$s" "SELECT INTO" 25006 "SELECT * INTO extra FROM orders"
  refused "$s" "nextval" 25006 "SELECT nextval('order_numbers')"
  refused "$s" "CREATE TEMP TABLE" 25006 "CREATE TEMP TABLE extra (n int)"
  refused "$s" "SELECT FOR UPDATE" 25006 "SELECT * FROM orders WHERE id = 1 FOR UPDATE"
  refused "$s" "EXPLAIN ANALYZE INSERT" 25006 "EXPLAIN ANALYZE INSERT INTO orders VALUES (0, 'x', NULL)"
  explain_creates "$s"
  refused "$s" "a DO block that writes" 25006 'DO $$ BEGIN DELETE FROM orders; END $$'
  refused "$s" "a SECURITY DEFINER function that writes" 25006 "SELECT add_order()"
  refused "$s" "the same function for the reading login" 25006 "SELECT add_order()" reader
  # PostgreSQL 14 lets a read-only transaction make a large object; only the ROLLBACK takes it back.
  if [[ $s == postgres14 ]]; then
    read_only "$s" writer "SELECT lo_create(0) > 0"
    [[ $out == t && $(admin_sql "$s" shop <<<"SELECT count(*) FROM pg_largeobject_metadata") == 0 ]] &&
      pass "$s: DOES NOT HOLD: lo_create runs read only; only our ROLLBACK takes it back" || fail "$s: lo_create: $out"
  else
    refused "$s" "a large object" 25006 "SELECT lo_create(0)"
  fi

  # Fine as the first thing of a transaction, so no control: the SELECT 1 is what stops them.
  local statement
  for statement in "SET TRANSACTION READ WRITE" "SELECT set_config('transaction_read_only', 'off', true)"; do
    read_only "$s" writer "$statement"
    [[ $out == *"ERROR:  25001"* ]] && pass "$s: after our SELECT 1, $statement is refused (25001)" ||
      fail "$s: $statement: $out"
  done
  sql "$s" writer <<<"BEGIN READ ONLY; SET TRANSACTION READ WRITE; DELETE FROM orders WHERE id = 1; ROLLBACK;"
  [[ $out != *ERROR:* ]] && pass "$s: without our SELECT 1 the mode can be switched: it is needed" ||
    fail "$s: without the SELECT 1: $out"

  # Outside a transaction both commit; inside ours they cannot.
  local before
  for statement in 'DO $$ BEGIN COMMIT; DELETE FROM orders; END $$' "CALL add_order_and_commit()"; do
    before="$(state_of_shop "$s")"
    read_only "$s" writer "$statement"
    [[ $out == *"ERROR:  2D000"* && $(state_of_shop "$s") == "$before" ]] &&
      pass "$s: COMMIT inside ${statement%% *} fails inside our transaction (2D000)" ||
      fail "$s: COMMIT inside ${statement%% *}: $out"
  done

  # A second statement: refused as one message, whatever it is.
  before="$(state_of_shop "$s")"
  read_only "$s" writer "SELECT 1\\; DROP TABLE orders"
  [[ $out == *"ERROR:  42601"* && $(state_of_shop "$s") == "$before" ]] &&
    pass "$s: two statements through the extended protocol are refused (42601)" ||
    fail "$s: two statements: $out"

  sql "$s" writer <<<"SET default_transaction_read_only = on; SET default_transaction_read_only = off;
BEGIN READ WRITE; UPDATE orders SET state = state WHERE id = 1; COMMIT;"
  [[ -z $out ]] && pass "$s: default_transaction_read_only holds nothing by itself" || fail "$s: default_transaction_read_only: $out"
}

# A statement may run this long in the checks of the time limit.
limit="SET statement_timeout = '1s';"

scenario_time_limit() { # server
  local s=$1 started
  read_only "$s" reader "SELECT set_config('statement_timeout', '0', false), pg_sleep(4)" "$limit"
  [[ $out == *"ERROR:  57014"* ]] && pass "$s: set_config in the statement does not lift its time limit" ||
    fail "$s: set_config lifted the limit: $out"
  read_only "$s" reader 'DO $$ BEGIN SET LOCAL statement_timeout = 0; PERFORM pg_sleep(4); END $$' "$limit"
  [[ $out == *"ERROR:  57014"* ]] && pass "$s: SET LOCAL in a DO block does not lift its time limit" ||
    fail "$s: SET LOCAL in DO lifted the limit: $out"
  # The finding: a block that catches query_canceled runs on, and no timer is left to stop it.
  started=$SECONDS
  read_only "$s" reader 'DO $$ BEGIN PERFORM pg_sleep(4); EXCEPTION WHEN query_canceled THEN PERFORM pg_sleep(4); END $$' "$limit"
  if [[ $code -eq 0 && $out != *ERROR:* ]] && ((SECONDS - started >= 4)); then
    pass "$s: DOES NOT HOLD: a DO block that catches query_canceled outlives statement_timeout ($((SECONDS - started)) s of 1 s)"
  else
    fail "$s: the block that catches query_canceled no longer outlives the limit: $out"
  fi
  endless "$s"
}

# Statements of `writer` that run on the server.
running() { # server
  admin_sql "$1" shop <<<"SELECT count(*) FROM pg_stat_activity WHERE usename = 'writer' AND state = 'active'"
}

# A block that catches every end of its time, over and over: what ends it, and what does not.
endless() { # server
  local s=$1 interval='500ms' client
  # The statement switches the server's look for a client that is gone off for itself.
  sql "$s" writer <<S &
SET client_connection_check_interval = '$interval';
SET statement_timeout = '1s';
BEGIN READ ONLY;
SELECT 1 \g /dev/null
DO \$\$ BEGIN SET LOCAL client_connection_check_interval = 0;
  LOOP BEGIN PERFORM pg_sleep(1); EXCEPTION WHEN query_canceled THEN NULL; END; END LOOP; END \$\$ \bind \g
S
  client=$!
  sleep 3
  admin_sql "$s" shop <<<"SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE usename = 'writer'" >/dev/null
  sleep 2
  [[ $(running "$s") == 1 ]] && pass "$s: DOES NOT HOLD: a cancel request does not end a block that catches it" ||
    fail "$s: the block that catches query_canceled ended by a cancel request"
  docker exec "$run_id-postgres" pkill -KILL -f "host=$s user=writer" || fail "$s: psql was not found"
  wait "$client" || true
  sleep 2
  [[ $(running "$s") == 1 ]] && pass "$s: DOES NOT HOLD: it runs on when its client is gone, also with the check for that set" ||
    fail "$s: the block ended when its client was gone"
  sql "$s" writer <<<"SELECT pg_terminate_backend(pid) FROM pg_stat_activity
    WHERE usename = 'writer' AND pid <> pg_backend_pid();"
  sleep 1
  [[ $out == t && $(running "$s") == 0 ]] && pass "$s: pg_terminate_backend by the same login ends it" ||
    fail "$s: pg_terminate_backend by the same login: $out, running $(running "$s")"
}

# What a login with more than reading may still do, read only: ANALYZE writes the table's row
# count where no ROLLBACK reaches.
scenario_maintain() {
  admin_sql postgres shop <<<"CREATE TABLE theirs (n int); INSERT INTO theirs SELECT generate_series(1, 3000);
    GRANT MAINTAIN ON theirs TO writer;" >/dev/null
  read_only postgres writer "ANALYZE theirs"
  [[ $(admin_sql postgres shop <<<"SELECT reltuples FROM pg_class WHERE relname = 'theirs'") == 3000 ]] &&
    pass "postgres: DOES NOT HOLD: ANALYZE with MAINTAIN writes, read only and rolled back" || fail "postgres: ANALYZE: $out"
  read_only postgres writer "LOCK TABLE theirs IN ACCESS EXCLUSIVE MODE"
  [[ $out != *ERROR:* ]] && pass "postgres: DOES NOT HOLD: MAINTAIN alone locks a table ACCESS EXCLUSIVE" ||
    fail "postgres: LOCK TABLE with MAINTAIN: $out"
  admin_sql postgres shop <<<"DROP TABLE theirs;" >/dev/null
}

scenario_does_not_hold() { # server
  local s=$1
  # COPY TO PROGRAM and server files, as the superuser.
  admin_sql "$s" shop <<'S' >/dev/null
BEGIN READ ONLY;
SELECT 1;
COPY (SELECT 1) TO PROGRAM 'cat >/tmp/ran-by-copy';
ROLLBACK;
S
  docker exec "$run_id-$s" test -s /tmp/ran-by-copy &&
    pass "$s: DOES NOT HOLD: COPY TO PROGRAM of a superuser runs inside BEGIN READ ONLY" ||
    fail "$s: COPY TO PROGRAM did not run"
  read_only "$s" writer "COPY (SELECT 1) TO PROGRAM 'id'"
  [[ $out == *"ERROR:  42501"* ]] && pass "$s: COPY TO PROGRAM of an ordinary login is refused (42501)" ||
    fail "$s: COPY TO PROGRAM as writer: $out"
  read_only "$s" writer "LOCK TABLE orders IN ACCESS EXCLUSIVE MODE"
  [[ $out != *ERROR:* ]] && pass "$s: DOES NOT HOLD: a login that may write locks a table ACCESS EXCLUSIVE, read only" ||
    fail "$s: LOCK TABLE as writer: $out"
  read_only "$s" reader "LOCK TABLE orders IN ACCESS EXCLUSIVE MODE"
  [[ $out == *"ERROR:  42501"* ]] && pass "$s: the reading login cannot lock a table ACCESS EXCLUSIVE (42501)" ||
    fail "$s: LOCK TABLE as reader: $out"

  # dblink: another connection, which knows nothing of our transaction. It connects as the
  # superuser over the server's socket, which needs no password here.
  admin_sql "$s" shop <<<"CREATE EXTENSION dblink;" >/dev/null
  local before after
  before="$(state_of_shop "$s")"
  admin_sql "$s" shop <<'S' >/dev/null
BEGIN READ ONLY;
SELECT 1;
SELECT dblink_exec('dbname=shop user=postgres', 'INSERT INTO orders VALUES (-5, ''x'', NULL)');
ROLLBACK;
S
  after="$(state_of_shop "$s")"
  [[ $before != "$after" ]] && pass "$s: DOES NOT HOLD: dblink writes from a read-only transaction, and ROLLBACK keeps it" ||
    fail "$s: dblink did not write"
  admin_sql "$s" shop <<<"DELETE FROM orders WHERE id = -5; DROP EXTENSION dblink;" >/dev/null
}

scenario_public_and_set_role() {
  sql postgres14 reader <<<"BEGIN; CREATE TABLE made_by_reader (n int); ROLLBACK;"
  [[ -z $out ]] && pass "postgres14: a login that was given nothing may create in the schema public" ||
    fail "postgres14: CREATE as the reading login: $out"
  sql postgres reader <<<"BEGIN; CREATE TABLE made_by_reader (n int); ROLLBACK;"
  [[ $out == *"ERROR:  42501"* ]] && pass "postgres: the newest does not let it (42501)" ||
    fail "postgres: CREATE as the reading login: $out"
  admin_sql postgres14 shop <<<"REVOKE CREATE ON SCHEMA public FROM PUBLIC;" >/dev/null
  sql postgres14 reader <<<"BEGIN; CREATE TABLE made_by_reader (n int); ROLLBACK;"
  [[ $out == *"ERROR:  42501"* ]] && pass "postgres14: after the REVOKE of the text to copy it may not (42501)" ||
    fail "postgres14: CREATE after the REVOKE: $out"

  local s
  for s in postgres postgres14; do
    sql "$s" sleeper <<<"DELETE FROM orders WHERE id = -1;"
    local direct=$out
    sql "$s" sleeper <<<"SET ROLE writer; DELETE FROM orders WHERE id = -1;"
    [[ $direct == *"ERROR:  42501"* && -z $out ]] &&
      pass "$s: a role that is not inherited is reached by SET ROLE alone" || fail "$s: SET ROLE: '$direct', '$out'"
  done
}

# The extended protocol by hand, on the server's socket: psql cannot ask `Execute` for a number
# of rows. Prints the kinds of the answers' messages and, for an error, its SQLSTATE.
extended_py='
import socket, struct, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(30)
s.connect("/var/run/postgresql/.s.PGSQL.5432")
f = s.makefile("rb")
def send(kind, body):
    s.sendall(kind + struct.pack("!I", len(body) + 4) + body)
def answers():
    kinds = ""
    while True:
        kind = f.read(1).decode()
        body = f.read(struct.unpack("!I", f.read(4))[0] - 4)
        kinds += kind
        if kind == "E":
            kinds += "[" + next(p[1:].decode() for p in body.split(b"\0") if p[:1] == b"C") + "]"
        if kind == "Z":
            return kinds
send(b"", struct.pack("!I", 196608) + b"user\0reader\0database\0shop\0\0")
answers()
for ours in (b"BEGIN READ ONLY\0", b"SELECT 1\0"):
    send(b"Q", ours)
    answers()
send(b"P", b"\0" + sys.argv[1].encode() + b"\0" + struct.pack("!H", 0))
send(b"B", b"\0\0" + struct.pack("!HHH", 0, 0, 0))
send(b"E", b"\0" + struct.pack("!I", int(sys.argv[2])))
send(b"S", b"")
print(answers())
'

extended() { # server, statement, rows
  docker exec -i --user postgres "$run_id-$1" python3 -I -c "$extended_py" "$2" "$3"
}

scenario_protocol() { # server
  local s=$1 got
  got="$(extended "$s" "SELECT id FROM orders ORDER BY id" 500)"
  [[ $got =~ ^12(D{500})sZ$ ]] && pass "$s: Execute with 500 rows sends 500 of 10,000 and PortalSuspended" ||
    fail "$s: Execute with a row count: ${got:0:80}"
  got="$(extended "$s" "SELECT 1; DROP TABLE orders" 0)"
  [[ $got == 'E[42601]Z' ]] && pass "$s: two statements in one Parse fail (42601)" || fail "$s: two statements in one Parse: $got"
}

# ---- MongoDB --------------------------------------------------------------------

make_mongo() {
  printf '{"admin":"%s","reader":"%s","writer":"%s"}\n' "$secret_admin" "$secret_reader" "$secret_writer" |
    docker exec -i "$run_id-mongo" sh -c 'umask 077; cat >/run/sy/passwords.json'
  docker exec "$run_id-mongo" mongosh --quiet --nodb /opt/sy/mongo-init.js >/dev/null 2>"$work/err" ||
    abort "mongo has no data: $(redacted <"$work/err")"
}

# What the checks in the MongoDB shell share. `check` prints one line for the script.
mongo_js_head='
const passwords = JSON.parse(require("fs").readFileSync("/run/sy/passwords.json", "utf8"));
const as = (user, database) => {
  const db = new Mongo("mongodb://mongo:27017/?directConnection=true&tls=true&tlsCAFile=/certs/ca.pem").getDB(database);
  db.auth(user, passwords[user]);
  return db;
};
const check = (ok, what) => print((ok ? "PASS " : "FAIL ") + what);
// The code of the error, or 0.
const code = (db, command) => {
  try { db.runCommand(command); return 0; } catch (error) { return error.code; }
};
'

mongo_js() { # the script on stdin; its standard output is the answer
  { printf '%s\n' "$mongo_js_head"; cat; } |
    docker exec -i "$run_id-mongo" sh -c 'umask 077; cat >/run/sy/check.js'
  docker exec "$run_id-mongo" mongosh --quiet --nodb /run/sy/check.js 2>&1 | redacted
}

scenario_mongo() {
  local line lines
  lines="$(mongo_js <<'J'
const reader = as("reader", "admin").getSiblingDB("shop"), writer = as("writer", "admin").getSiblingDB("shop"), admin = as("admin", "admin");
const count = () => admin.getSiblingDB("shop").orders.countDocuments();
const all = () => admin.getSiblingDB("shop").getCollectionNames().sort().join(",");

const read = { find: "orders", limit: 1 };
const reading = [
  read,
  { aggregate: "orders", pipeline: [{ $match: { state: "stuck" } }, { $limit: 1 }], cursor: {} },
  { count: "orders" }, { distinct: "orders", key: "state" }, { listCollections: 1 }, { listIndexes: "orders" },
  { collStats: "orders" }, { dbStats: 1 }, { explain: read },
];
for (const command of reading) {
  check(code(reader, command) === 0, `mongo: the role read may ${Object.keys(command)[0]}`);
}
check(code(reader.getSiblingDB("admin"), { listDatabases: 1 }) === 0, "mongo: the role read may listDatabases");

const before = [count(), all()].join();
const out = { aggregate: "orders", pipeline: [{ $out: "copied" }], cursor: {} };
const merge = { aggregate: "orders", pipeline: [{ $merge: { into: "merged" } }], cursor: {} };
const refusedCommands = {
  "$out": out, "$merge": merge,
  insert: { insert: "orders", documents: [{ _id: 0 }] },
  update: { update: "orders", updates: [{ q: {}, u: { $set: { state: "x" } } }] },
  delete: { delete: "orders", deletes: [{ q: {}, limit: 0 }] },
};
for (const [name, command] of Object.entries(refusedCommands)) {
  check(code(reader, command) === 13, `mongo: the role read is refused ${name} (13 Unauthorized)`);
}
check([count(), all()].join() === before, "mongo: nothing changed by what was refused");
// Without this the refusals above could be of a wrong command.
check(code(writer, out) === 0 && code(writer, merge) === 0, "mongo: $out and $merge do write for a login that may");

const status = reader.runCommand({ connectionStatus: 1, showPrivileges: true }).authInfo;
const actions = [...new Set(status.authenticatedUserPrivileges.flatMap(p => p.actions))];
check(actions.includes("find") && !actions.includes("insert"),
  "mongo: connectionStatus with showPrivileges shows the privileges of the login");
const writes = ["insert", "update", "remove", "createCollection", "createIndex", "dropCollection", "dropIndex"];
const ofRole = admin.runCommand({ rolesInfo: { role: "read", db: "shop" }, showPrivileges: true }).roles[0]
  .inheritedPrivileges.flatMap(p => p.actions);
check(!ofRole.some(a => writes.includes(a)) && actions.every(a => ofRole.includes(a)),
  "mongo: the role read holds no action that writes, and the login has no more than the role");

// What `yard` must count as reading, in the pinned version.
const known = "changeStream collStats dbHash dbStats find killCursors listCollections listIndexes listSearchIndexes planCacheRead";
check([...new Set(ofRole)].sort().join(" ") === known, "mongo: the actions of the role read are the recorded ones: " + known);

// The time limit of a command.
const slow = { aggregate: "orders", pipeline: [{ $lookup: { from: "orders", pipeline: [], as: "all" } },
  { $unwind: "$all" }, { $group: { _id: null, n: { $sum: 1 } } }], cursor: {}, allowDiskUse: true, maxTimeMS: 500 };
check(code(reader, slow) === 50, "mongo: maxTimeMS stops a slow aggregate (50)");
J
)" || abort "mongosh did not run the checks: $lines"
  [[ -n $lines ]] || abort "mongosh said nothing"
  while IFS= read -r line; do
    case $line in
      'PASS '*) pass "${line#PASS }" ;;
      'FAIL '*) fail "${line#FAIL }" ;;
      *) fail "mongosh said: $line" ;;
    esac
  done <<<"$lines"
}

# ==== through Core and `yard query` ===============================================

# Built with nothing of the caller's environment but what cargo needs.
build_programs() {
  say "building Switchyard's Core, yard and Runner"
  local keep=(HOME="$HOME" PATH="$PATH" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}") name target
  for name in CARGO_HOME RUSTUP_HOME RUSTUP_TOOLCHAIN CARGO_TARGET_DIR; do
    [[ -z ${!name:-} ]] || keep+=("$name=${!name}")
  done
  (cd "$root" && build env -i "${keep[@]}" cargo build -q -p switchyard-core -p yard -p switchyard-runner) ||
    abort "Core, yard and the Runner did not build"
  target="${CARGO_TARGET_DIR:-$root/target}/debug"
  mkdir "$work/bin"
  cp "$target/switchyard-core" "$target/yard" "$target/switchyard-runner" "$work/bin/"
  chmod 755 "$work/bin/"*
}

# ---- the computers --------------------------------------------------------------

in_agent() { docker exec -i "$run_id-agent" "$@"; }
in_core() { docker exec -i "$run_id-core" "$@"; }
# The sshd that forwards (`server`), the one that does not (`closed`) and the host (`box`).
in_root() { local name=$1; shift; docker exec -i --user root "$run_id-$name" "$@"; }

# Lines of a container's log that match. A look-up that fails is a failure, and prints -1, which
# no count of the checks equals.
log_lines() { # container, pattern
  local text count status=0
  if ! text="$(docker logs "$run_id-$1" 2>&1)"; then
    fail "the log of $1 could not be read"
    echo -1
    return 0
  fi
  count="$(printf '%s\n' "$text" | grep -acE -- "$2")" || status=$?
  if ((status > 1)); then
    fail "the search of the log of $1 failed: exit $status"
    echo -1
    return 0
  fi
  echo "$count"
}

wait_log() { # container, pattern, how often
  local deadline=$((SECONDS + 90))
  while (($(log_lines "$1" "$2") < $3)); do
    ((SECONDS < deadline)) || abort "the log of $1 did not show '$2'"
    sleep 0.2
  done
}

# Waits until the command answers 0; else the run ends.
await() { # seconds, what, command...
  local deadline=$((SECONDS + $1)) what=$2
  shift 2
  until "$@"; do
    ((SECONDS < deadline)) || abort "$what"
    sleep 0.3
  done
}

# Images and the sshd are those of scripts/servers-real, which is only read.
start_computers() {
  local name label=(--label "sy-database-run=$run_id")
  local common=("${label[@]}" --network "$run_id")
  build docker build -q "${label[@]}" -t "$run_id-servers" "$root/scripts/servers-real" >/dev/null ||
    abort "the image of scripts/servers-real did not build"
  docker volume create "${label[@]}" "$run_id" >/dev/null || abort "no volume"
  for name in server closed box; do
    docker run -d --name "$run_id-$name" "${common[@]}" --network-alias "$name" --user root "$run_id-servers" \
      /opt/sy/server-start.sh start >/dev/null || abort "the $name did not start"
    wait_log "$name" 'Server listening on 0\.0\.0\.0' 1
  done
  # sshd takes the first value it reads; it reads its file again on HUP.
  in_root closed sed -i '1i AllowTcpForwarding no' /etc/ssh/sy/sshd_config
  in_root box sed -i '1i SetEnv XDG_RUNTIME_DIR=/home/key/run' /etc/ssh/sy/sshd_config
  for name in closed box; do
    # shellcheck disable=SC2016 # $(cat ...) is for the shell in the container.
    in_root "$name" sh -c 'kill -HUP "$(cat /run/sshd-sy.pid)"'
    wait_log "$name" 'Server listening on 0\.0\.0\.0' 2
  done

  docker create --init --name "$run_id-agent" "${common[@]}" -v "$run_id:/run/sy" -e SWITCHYARD_SOCKET=/run/sy/core.sock \
    -e SWITCHYARD_AWS=/opt/sy/fake-aws.sh -e AWS_CONFIG_FILE=/opt/sy/aws-config "$run_id-servers" >/dev/null || abort "the agent's computer was not made"
  docker create --name "$run_id-core" "${common[@]}" -v "$run_id:/run/sy" \
    --tmpfs /run/sy-secrets:mode=0700,uid=1000,gid=1000 \
    -e HOME=/home/tester -e PATH=/home/tester/bin:/usr/bin:/bin -e TERM=xterm-256color \
    -e XDG_RUNTIME_DIR=/home/tester/run -e DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent \
    -e SWITCHYARD_SOCKET=/run/sy/core.sock -e SWITCHYARD_DATA_DIR=/home/tester/data \
    -e SWITCHYARD_AGENT_SOCKET_DIR=/home/tester/agents -e SWITCHYARD_SECRET_STORE=secret-service \
    -e SWITCHYARD_CLAUDE=/home/tester/bin/fake-agent -e SWITCHYARD_CODEX=/bin/false \
    -e SWITCHYARD_AWS=/opt/sy/fake-aws.sh -e AWS_CONFIG_FILE=/opt/sy/aws-config -e SY_SECRETS=/run/sy-secrets \
    "$run_id-servers" /opt/sy/core-start.sh >/dev/null || abort "Core's computer was not made"
  # Copied, not mounted: ssh runs `yard` only when it belongs to root or its own user.
  docker cp "$work/bin/switchyard-core" "$run_id-core:/opt/sy/" >/dev/null
  cp "$root/scripts/databases-real/fake-aws.sh" "$work/bin/"
  chmod 755 "$work/bin/fake-aws.sh"
  for name in core agent; do
    docker cp "$work/bin/yard" "$run_id-$name:/opt/sy/" >/dev/null
    docker cp "$work/bin/fake-aws.sh" "$run_id-$name:/opt/sy/" >/dev/null
    docker cp "$root/scripts/databases-real/aws-config" "$run_id-$name:/opt/sy/" >/dev/null
  done
  docker start "$run_id-agent" >/dev/null || abort "the agent's computer did not start"
  if in_agent awk 'NR > 1 && $2 == "00000000" { found = 1 } END { exit !found }' /proc/net/route; then
    abort "the computers have a way out"
  fi

  # The key of the agent's computer, taken by the user `key` of each sshd.
  in_agent sh -c 'umask 077; mkdir -p /run/sy/keys && ssh-keygen -q -t ed25519 -N "" -f /run/sy/keys/id_key'
  for name in server closed box; do
    # shellcheck disable=SC2016 # for the shell in the container.
    in_agent cat /run/sy/keys/id_key.pub | in_root "$name" sh -c 'install -d -m 700 -o key -g key /home/key/.ssh &&
      cat >/home/key/.ssh/authorized_keys && chown key: /home/key/.ssh/authorized_keys'
  done

  docker start "$run_id-core" >/dev/null || abort "Core did not start"
  await 60 "Core did not start" in_core test -S /run/sy/core.sock
  printf 'Host box\n  User key\n  IdentityFile /run/sy/keys/id_key\n' | in_core sh -c 'umask 077; mkdir -p ~/.ssh; cat >~/.ssh/config'
  { printf 'box '; in_root box cut -d' ' -f1,2 /etc/ssh/sy/host.pub; } | in_core sh -c 'umask 077; cat >~/.ssh/known_hosts'
  # The token the stand-in `aws` gives; `try` runs it on Core's computer, `query` on the agent's.
  for name in core agent; do
    printf '%s\n' "$secret_token" | docker exec -i "$run_id-$name" sh -c 'umask 077; cat >/tmp/aws-token'
  done
}

# ---- what the databases hold for this part --------------------------------------

role_password() { # server, role, [password_encryption]
  local secret="secret_$2"
  # Not in the server's log, which the checks read.
  printf "SET log_statement = 'none';\nSET password_encryption = '%s';\nALTER ROLE %s PASSWORD '%s';\n" \
    "${3:-scram-sha-256}" "$2" "${!secret}" | admin_sql "$1" shop >/dev/null || abort "$2 of $1 got no password"
}

make_part_two_data() {
  admin_sql postgres shop <<'S' >/dev/null || abort "postgres has no data for the part through Core"
CREATE TABLE cols_only (a int, b int);
CREATE SEQUENCE counters;
CREATE TABLE theirs (n int);
CREATE TABLE owned_by (n int);
CREATE ROLE columns LOGIN;    GRANT INSERT (a) ON cols_only TO columns;
CREATE ROLE sequencer LOGIN;  GRANT UPDATE ON SEQUENCE counters TO sequencer;
CREATE ROLE maintainer LOGIN; GRANT MAINTAIN ON theirs TO maintainer;
CREATE ROLE keeper LOGIN;     ALTER TABLE owned_by OWNER TO keeper;
CREATE ROLE signaller LOGIN;  GRANT pg_signal_backend TO signaller;
CREATE ROLE maker LOGIN CREATEROLE;
CREATE ROLE md5user LOGIN;    CREATE ROLE clearuser LOGIN;
CREATE ROLE slow LOGIN;
CREATE ROLE tokenuser LOGIN;  GRANT pg_read_all_data TO tokenuser;
S
  local name
  for name in columns sequencer maintainer keeper signaller maker clearuser slow; do role_password postgres "$name"; done
  role_password postgres md5user md5
  role_password postgres tokenuser
  # The token is tokenuser's password.
  printf "SET log_statement = 'none';\nALTER ROLE tokenuser PASSWORD '%s';\n" "$secret_token" |
    admin_sql postgres shop >/dev/null || abort "tokenuser got no token"
  # Part one takes this away; the check of the login must find it on a fresh server.
  admin_sql postgres14 shop <<<"GRANT CREATE ON SCHEMA public TO PUBLIC;" >/dev/null
  local made
  made="$(mongo_js <<'J'
const shop = as("admin", "admin").getSiblingDB("shop");
shop.people.insertOne({ _id: 1, contact: { email: "nested@example.invalid" }, name: "n" });
shop.people.insertOne({ _id: 2, extra: "x" });
check(shop.runCommand({ profile: 2 }).ok === 1, "profiler");
J
)"
  [[ $made == "PASS profiler" ]] || abort "mongo has no data for the part through Core: $made"
}

# The certificate postgres shows from now on; `postgres` puts the first one back.
server_cert() { # name of make-certs.sh
  cp "$work/certs/$1.crt" "$work/server.crt"
  cp "$work/certs/$1.key" "$work/server.key"
  docker cp "$work/server.crt" "$run_id-postgres:/certs/server.crt" >/dev/null
  docker cp "$work/server.key" "$run_id-postgres:/certs/server.key" >/dev/null
  docker exec --user root "$run_id-postgres" sh -c 'chown postgres:postgres /certs/server.key &&
    chmod 600 /certs/server.key && chmod 644 /certs/server.crt' || abort "the certificate $1 was not put in place"
  admin_sql postgres postgres <<<"SELECT pg_reload_conf();" >/dev/null
  sleep 1
}

# ---- Core -----------------------------------------------------------------------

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

# rpc METHOD, parameters on stdin: the result. A request that fails ends the run.
rpc() { in_core python3 -I -c "$rpc_py" "$1" || abort "the request $1 to Core failed"; }

# The result, or the error's code.
rpc_code() {
  local answer code=0
  answer="$(in_core python3 -I -c "$rpc_py" "$1" 2>/dev/null)" || code=$?
  case $code in
    0 | 3) echo "$answer" ;;
    *) abort "$1 was not asked" ;;
  esac
}

session=""
session_state() { jq -n --arg id "$1" '{id:$id}' | rpc sessions.get | jq -r .state; }
runs() { [[ $(session_state "$1") == running || $(session_state "$1") == waiting_on_me ]]; }
prepared() { [[ $(session_state "$1") != preparing ]]; }

# A session whose agent runs: its terminal is `yard run` on a pty on Core's computer.
start_agent() { # parameters of sessions.create
  local id
  id="$(rpc sessions.create <<<"$1" | jq -re .id)" || abort "no agent was made"
  await 180 "the agent's folder was not prepared" prepared "$id"
  docker exec -d "$run_id-core" sh -c "sleep infinity | script -qfc '/opt/sy/yard run $id' /dev/null >>/home/tester/terminal.log 2>&1"
  await 180 "the agent does not run" runs "$id"
  started_session=$id
}

scenario_agent() {
  rpc settings.save >/dev/null <<<'{"settings":{"check_for_updates":false}}'
  start_agent '{"workspace":{"kind":"scratch"}}'
  session=$started_session
  pass "an agent runs in a Core of this tree, and its computer has no way out"
}

scenario_capability() {
  rpc system.ping </dev/null | jq -e '.capabilities | index("databases")' >/dev/null ||
    abort "this Core does not offer databases: system.ping has no capability databases"
}

# ---- the databases of the agent -------------------------------------------------

servers_list() { jq -n --arg s "${1:-$session}" '{session_id:$s}' | rpc servers.list; }
server_of() { servers_list | jq -c --arg n "$1" '.servers[] | select(.name == $n)'; }
server_id() { server_of "$1" | jq -re .id; }
field_of() { server_of "$1" | jq -r "$2"; } # name, jq filter
with_id() { jq -n --arg s "$session" --arg i "$(server_id "$1")" '{session_id:$s,id:$i}'; }
remove_server() {
  local name
  for name in "$@"; do with_id "$name" | rpc servers.remove >/dev/null; done
}
try_server() { with_id "$1" | rpc servers.try >/dev/null; }

# Adds a database, or changes it when the name is there. The secret is on stdin, empty for none.
# `change` is a jq filter on the ServerInput; $ca is the text of the authority's file.
save_database() { # name, protocol, address, user, authority ('' for none), [change], [session]
  local id to=${7:-$session} ca=/dev/null
  id="$(servers_list "$to" | jq -r --arg n "$1" '.servers[] | select(.name == $n) | .id')"
  [[ -z $5 ]] || ca="$work/certs/$5.crt"
  jq -Rs --arg s "$to" --arg id "$id" --arg n "$1" --arg p "$2" --arg a "$3" --arg u "$4" --rawfile ca "$ca" --arg cn "$5.crt" \
    'rtrimstr("\n") as $secret
      | {session_id: $s, server: ({name: $n, protocol: $p, address: $a, user: $u, auth: "password", database: "shop",
            tls: (if $ca == "" then {mode: "public"} else {mode: "ca", ca: $ca} end)}
          + (if $ca == "" then {} else {ca_name: $cn} end) + (if $id == "" then {} else {id: $id} end)
          | '"${6:-.}"')}
      + (if $secret == "" then {} else {secret: $secret} end)' |
    rpc servers.save >/dev/null
}

# A database of postgres under its RSA authority, for a login of make_part_two_data or part one.
reading() { # name, login, [change], [address], [authority]
  local secret="secret_$2"
  save_database "$1" postgres "${4:-postgres}" "$2" "${5:-ca-rsa}" "${3:-.}" <<<"${!secret}"
}

mongo_database() { # name, login, [change]
  local secret="secret_$2"
  save_database "$1" mongodb mongo "$2" ca-rsa "${3:-.}" <<<"${!secret}"
}

# ---- the passwords that must not be found ---------------------------------------

# Whether a password is in a file of this run, here on the host: 0 yes, 1 no. A search that
# fails ends the run: a failed search is not a clean one.
secret_in() { # file
  local status=0
  grep -qaF -f <(printf '%s\n' "$secrets") "$1" || status=$?
  case $status in
    0 | 1) return "$status" ;;
    *) abort "the search of $1 for a password failed: exit $status" ;;
  esac
}

# Whether one of the lines on standard input is in a file of a computer, as root: 0 yes, 1 no.
# The paths are of the computer; a path that is not there is a failed search.
files_hold() { # computer, paths...
  local computer=$1 status=0
  shift
  docker exec -i --user root "$run_id-$computer" grep -rqsaF -D skip --exclude=aws-token -f - "$@" || status=$?
  case $status in
    0 | 1) return "$status" ;;
    *) abort "the search of the files of $computer failed: exit $status" ;;
  esac
}

# Python of the process search: one of the lines on standard input is in the command line or the
# environment of a process. Exit 0 yes, 1 no, 2 a failed read. A process that ends meanwhile is
# passed over; one of another user cannot be read by this user, and is passed over too (here
# only the init of a container and sshd, which hold no password).
secret_processes_py='
import errno, glob, sys
needles = [line.encode() for line in sys.stdin.read().split("\n") if line]
try:
    for path in glob.glob("/proc/[0-9]*/cmdline") + glob.glob("/proc/[0-9]*/environ"):
        try:
            data = open(path, "rb").read()
        except OSError as error:
            if error.errno in (errno.ENOENT, errno.ESRCH, errno.EACCES):
                continue
            raise
        if any(needle in data for needle in needles):
            sys.exit(0)
    sys.exit(1)
except OSError:
    sys.exit(2)
'

# Whether one of the lines on standard input is in a command line or an environment of a process of
# a computer: 0 yes, 1 no. A failed search ends the run. On the host it runs as `key`, whose
# processes (the Runner, yard) root could not read.
processes_hold() { # computer
  local status=0 as=()
  [[ $1 != box ]] || as=(--user key)
  docker exec -i "${as[@]}" "$run_id-$1" python3 -I -c "$secret_processes_py" || status=$?
  case $status in
    0 | 1) return "$status" ;;
    *) abort "the search of the processes of $1 failed: exit $status" ;;
  esac
}

# Searches what a password must not reach, and reports it. The test itself gives a password in
# these places, which are not searched: /tmp/aws-token, where the stand-in `aws` reads its token
# (on Core and the agent's computer, --exclude=aws-token); /run/sy/admin-password, /tmp/pgpass and
# /tmp/sent-without-tls, which are in the database containers, not here. Core's key store,
# /run/sy-secrets, holds the passwords on purpose and is not searched.
search_for_secrets() {
  local found=""
  # Positive control: Core's log holds a line that must be there, so the search of it can find one.
  in_core sh -c 'echo sy-log-marker >/proc/1/fd/1' || abort "Core's log got no marker"
  wait_log core 'sy-log-marker' 1

  docker logs "$run_id-core" >"$work/log-core" 2>&1 || abort "Core's log could not be read"
  if secret_in "$work/log-core"; then found+=" Core's log"; fi
  if files_hold core /home/tester /run/sy /tmp <<<"$secrets"; then found+=" files of Core"; fi
  if files_hold agent /home/tester /run/sy /tmp <<<"$secrets"; then found+=" files of the agent's computer"; fi
  if files_hold box /home/key /tmp /opt/sy <<<"$secrets"; then found+=" files of the host"; fi
  if [[ -n $found ]]; then
    fail "a password is in:$found"
  else
    pass "no password in the files or Core's log of Core, the agent's computer or the host"
  fi
}

# ---- what an agent runs ---------------------------------------------------------

agent_yard() {
  if [[ -n $yard_below_run ]]; then
    yard_below_run 120 "$@"
  else
    docker exec -i -e "SWITCHYARD_SESSION_ID=$session" "$run_id-agent" timeout 120 /opt/sy/yard "$@"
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

agent_yard_as() { # session, arguments of yard
  local id=$1
  shift
  docker exec -i -e "SWITCHYARD_SESSION_ID=$id" "$run_id-agent" timeout 120 /opt/sy/yard "$@" </dev/null
}

# Sets code, out, err, took.
yard_does() {
  local started=$SECONDS
  code=0
  agent_yard "$@" </dev/null >"$work/out" 2>"$work/err" || code=$?
  took=$((SECONDS - started))
  # Before the output is redacted: a password in it is a failure.
  if secret_in "$work/out"; then fail "yard $1 printed a password on its standard output"; fi
  if secret_in "$work/err"; then fail "yard $1 printed a password on its standard error"; fi
  out="$(redacted <"$work/out")"
  err="$(redacted <"$work/err")"
}
query() { yard_does query "$@"; } # name, statement, options...

# Lines of rows, without the header.
rows() { printf '%s\n' "$out" | tail -n +2 | grep -c . || true; }

gives() { # name, statement, the rows as they are printed, what
  query "$1" "$2"
  if [[ $code -eq 0 && $(printf '%s\n' "$out" | tail -n +2) == "$3" ]]; then
    pass "$4"
  else
    fail "$4: exit $code, output '${out:0:200}': ${err:0:300}"
  fi
}

# Nothing ran: exit 255 and `yard query: NAME: ...SENTENCE...`.
not_run() { # name, statement, part of the sentence, what
  query "$1" "$2"
  if [[ $code -eq 255 && -z $out && $err == *"yard query: $1: "*"$3"* ]]; then
    pass "$4"
  else
    fail "$4: exit $code, output '${out:0:200}': ${err:0:300}"
  fi
}

# Logins the database saw, good and bad. The counts are taken when it has had time to write them.
logins() { # postgres|postgres14, login
  sleep 1
  log_lines "$1" "connection authorized: user=$2 |authentication failed for user \"$2\""
}
# Those of the login `reader`.
mongo_logins() {
  sleep 1
  log_lines mongo '"msg":"(Successfully authenticated|Failed to authenticate|Authentication succeeded|Authentication failed)".*"user":"reader"'
}
# Lines of the server's log that hold a statement with this text.
statements() { sleep 1; log_lines "$1" "(statement|execute [^:]*): .*$2"; } # server, marker
mongo_statements() { # marker in the filter
  mongo_js <<J | tail -n 1
print(as("admin", "admin").getSiblingDB("shop").system.profile.countDocuments({ "command.filter.state": "$1" }));
J
}

# ---- reading only, and able to write --------------------------------------------

scenario_reads_only() {
  local before name had
  before="$(logins postgres reader)"
  reading pg reader
  try_server pg
  [[ $(field_of pg .state) == ready && $(field_of pg .access.reads_only) == true ]] ||
    fail "a reading login after Try: $(server_of pg | jq -c '{state, problem, access}')"
  gives pg "SELECT count(*) FROM orders WHERE state = 'stuck' /* sy-seen */" 1000 \
    "a login that can only read gets its rows through yard query"
  (($(logins postgres reader) > before)) || abort "the search of the log does not see a login"
  (($(statements postgres sy-seen) > 0)) || abort "the search of the log does not see a statement"
  mongo_database mg reader
  before="$(mongo_logins)"
  query mg '{"count":"orders","query":{"state":"stuck"}}'
  [[ $code -eq 0 && $out == *1000* ]] && pass "a reading login of MongoDB gets its answer" ||
    fail "count on MongoDB: exit $code: $out $err"
  (($(mongo_logins) > before)) || abort "the search of MongoDB's log does not see a login"
  query mg '{"find":"orders","filter":{"state":"sy-read-marker"}}'
  [[ $code -eq 0 && $(mongo_statements sy-read-marker) -ge 1 ]] || abort "MongoDB's profiler does not see a statement: $err"

  had=$failures
  for name in '{"listCollections":1}' '{"listIndexes":"orders"}' '{"distinct":"orders","key":"state"}' \
    '{"dbStats":1}' '{"collStats":"orders"}' '{"listDatabases":1}' \
    '{"aggregate":"orders","pipeline":[{"$limit":1}],"cursor":{}}' '{"explain":{"find":"orders"}}'; do
    query mg "$name"
    [[ $code -eq 0 ]] || fail "$name of a reading login: exit $code: $err"
  done
  ((failures > had)) || pass "every allowed command of MongoDB runs for the role read"

  # The first word lets these through: it is the read-only transaction that refuses them.
  had=$failures
  local sqlstate=$'(^|\n)[0-9A-Z]{5}: '
  for name in "WITH x AS (DELETE FROM orders RETURNING *) SELECT * FROM x" "SELECT nextval('order_numbers')" \
    "SELECT * FROM orders WHERE id = 1 FOR UPDATE" "SELECT 1 AS n INTO made_by_agent" "SELECT add_order()" \
    "SELECT set_config('transaction_read_only', 'off', true)" "SELECT 1; DROP TABLE orders"; do
    local state
    state="$(state_of_shop postgres)"
    query pg "$name"
    [[ $code -eq 1 && $err =~ $sqlstate && $(state_of_shop postgres) == "$state" ]] ||
      fail "'$name' is not refused by the database: exit $code: $err"
  done
  ((failures > had)) || pass "what passes the first word and writes is refused by the database: exit 1, its code and message"
  # These the database would run inside a read-only transaction: `yard` sends none of them.
  local state_before row
  state_before="$(state_of_shop postgres)"
  for row in "EXPLAIN ANALYZE CREATE TABLE made_by_agent AS SELECT 1|CREATE is not one of" \
    "EXPLAIN ANALYZE SELECT 1 INTO made_by_agent|EXPLAIN with INTO would make a table." \
    "EXPLAIN ANALYZE INSERT INTO orders VALUES (0, 'x', NULL)|EXPLAIN with INTO would make a table." \
    "EXPLAIN ANALYZE DELETE FROM orders|DELETE is not one of"; do
    not_run pg "${row%|*}" "${row##*|}" "'${row%|*}' is refused before it is sent"
  done
  [[ $(state_of_shop postgres) == "$state_before" && $(statements postgres made_by_agent) -eq 1 ]] ||
    fail "EXPLAIN that writes: the shop changed, or the statement was sent: $(statements postgres made_by_agent) lines"
  gives pg "EXPLAIN (COSTS OFF) SELECT 1" Result "EXPLAIN of a SELECT runs"
  query pg "SELECT 1/0"
  [[ $code -eq 1 && $err == *22012:* ]] && pass "a wrong statement is exit 1 with the database's code" ||
    fail "SELECT 1/0: exit $code: $err"
  remove_server pg mg
}

# The login can write: named at Try, never given the statement or the password again.
held_back() { # name, finding (part of it), login, what
  try_server "$1"
  local found
  found="$(field_of "$1" '.access.findings // [] | join(" ")')"
  if [[ $(field_of "$1" .state) == needs_you && $(field_of "$1" .problem.kind) == can_write &&
    $(field_of "$1" .problem.text) == "This login can write: "*"Use a login that can only read." &&
    $found == *"$2"* ]]; then
    pass "$4 is named as able to write"
  else
    fail "$4: $(server_of "$1" | jq -c '{state, problem, access}')"
  fi
}

scenario_can_write() {
  local marker before attempt
  # Not tried first: the check runs on the query's own connection, and the statement is not sent.
  reading pg writer
  marker=sy-never-sent-1
  not_run pg "SELECT '$marker'" "This login can write:" "a login that can write runs no statement"
  [[ $(statements postgres "$marker") -eq 0 ]] && pass "no statement of it is in the database's log" ||
    fail "the statement of a login that can write reached the database"
  before="$(logins postgres writer)"
  not_run pg "SELECT '$marker'" "This login can write:" "it is not tried again"
  attempt="$(secret_by_hand pg)"
  [[ $(logins postgres writer) -eq $before && $attempt == -32004 ]] &&
    pass "a login that can write gets no password again until the owner acts" ||
    fail "after can_write: $(($(logins postgres writer) - before)) logins, servers.secret: $attempt"
  held_back pg orders writer "a login with INSERT"
  remove_server pg

  mongo_database mg writer
  marker=sy-never-sent-2
  not_run mg "{\"find\":\"orders\",\"filter\":{\"state\":\"$marker\"}}" "This login can write:" \
    "a MongoDB login that can write runs no command"
  [[ $(mongo_statements "$marker") -eq 0 ]] && pass "no command of it reached MongoDB" ||
    fail "the command of a MongoDB login that can write ran"
  held_back mg insert writer "a MongoDB login with readWrite"
  remove_server mg
}

# The design's list of rights that are a write. The words of a finding are yard's own: what is
# looked for is the name of the thing.
scenario_findings() {
  local row login name
  for row in 'sleeper|orders|a right reached only by SET ROLE' 'columns|cols_only|a right on one column' \
    'sequencer|counters|UPDATE on a sequence' 'maintainer|theirs|MAINTAIN' 'keeper|owned_by|a table of its own' \
    'signaller|pg_signal_backend|a predefined role that is no reading one' 'maker|It may create roles.|CREATEROLE'; do
    IFS='|' read -r login name what <<<"$row"
    reading "f-$login" "$login"
    held_back "f-$login" "$name" "$login" "$what"
    remove_server "f-$login"
  done
}

scenario_public_schema() {
  reading old reader . postgres14 ca-p384
  held_back old public reader "PostgreSQL 14: a fresh login, which may create in the schema public,"
  admin_sql postgres14 shop <<<"REVOKE CREATE ON SCHEMA public FROM PUBLIC;" >/dev/null
  try_server old
  [[ $(field_of old .state) == ready && $(field_of old .access.reads_only) == true ]] &&
    pass "PostgreSQL 14: after the REVOKE of the text to copy it reads only, over an ECDSA P-384 authority" ||
    fail "after the REVOKE: $(server_of old | jq -c '{state, problem, access}')"
  remove_server old
  servers_list | jq -e '.database_howto.postgres | test("REVOKE CREATE ON SCHEMA public")' >/dev/null ||
    fail "the text to copy has no REVOKE for the schema public"
}

scenario_refused_statements() {
  local marker=sy-never-sent-3 row statement word
  reading pg reader
  mongo_database mg reader
  for row in "COPY orders TO PROGRAM 'id' /* $marker */|COPY" "DO \$\$ BEGIN PERFORM '$marker'; END \$\$|DO" \
    "DELETE FROM orders WHERE state = '$marker'|DELETE" "  /* x */ SET statement_timeout = 0 /* $marker */|SET"; do
    statement="${row%|*}" word="${row##*|}"
    not_run pg "$statement" "yard query only reads: $word is not one of" "$word is refused by its first word"
  done
  [[ $(statements postgres "$marker") -eq 0 ]] && pass "nothing of what was refused reached the database" ||
    fail "a refused statement is in the database's log"
  not_run mg "{\"insert\":\"orders\",\"documents\":[{\"state\":\"$marker\"}]}" "insert is not one of" "insert is refused"
  not_run mg "{\"aggregate\":\"orders\",\"pipeline\":[{\"\$out\":\"copied\"}],\"cursor\":{}}" "\$out writes." '$out is refused'
  not_run mg "{\"find\":\"orders\",\"filter\":{\"\$where\":\"true\"}}" "\$where runs JavaScript." '$where is refused'
  gives pg "SELECT count(*) FROM orders" 10000 "the table is there, with every row"

  yard_does connect pg
  [[ $code -eq 255 && $err == *"pg is a database. Use \`yard query pg\`."* ]] &&
    pass "yard connect of a database says to use yard query" || fail "yard connect pg: exit $code: $err"
  yard_does servers
  [[ $code -eq 0 && $out == *pg*Postgres* && $out == *mg*MongoDB* ]] && pass "yard servers lists the databases" ||
    fail "yard servers: exit $code: $out"
  save_server_ssh gate server
  query gate "SELECT 1"
  [[ $code -eq 255 && -z $out && $err == *"yard query: gate is a server. Use \`yard connect gate\`."* ]] &&
    pass "yard query of a server says to use yard connect" || fail "yard query gate: exit $code: $err"
  remove_server pg mg gate
}

# A mongod that was started without access control: whoever connects may write.
scenario_no_access_control() {
  local name=mongo-open
  docker create --name "$run_id-$name" --label "sy-database-run=$run_id" --network "$run_id" --network-alias "$name" \
    --tmpfs /data/db --tmpfs /data/configdb "$run_id-mongo" mongod --bind_ip_all --tlsMode requireTLS \
    --tlsCertificateKeyFile /certs/server.pem --tlsCAFile /certs/ca.pem --tlsAllowConnectionsWithoutCertificates \
    >/dev/null || abort "$name was not made"
  give_certs "$name" "$name" ca-rsa
  docker start "$run_id-$name" >/dev/null || abort "$name did not start"
  # Its healthcheck asks for localhost, which the certificate names too.
  wait_healthy "$name"
  save_database open mongodb "$name" reader ca-rsa <<<"$secret_reader"
  not_run open '{"count":"orders"}' "This login can write:" "a mongod without access control runs no command"
  held_back open "access control" reader "a mongod without access control"
  remove_server open
  docker rm -f -v "$run_id-$name" >/dev/null || fail "$name could not be removed"
}

# ---- limits and output ----------------------------------------------------------

active_on_postgres() { admin_sql postgres shop <<<"SELECT count(*) FROM pg_stat_activity WHERE usename = 'reader' AND state = 'active'"; }
none_active() { [[ $(active_on_postgres) == 0 ]]; }
some_active() { [[ $(active_on_postgres) != 0 ]]; }

scenario_row_limit() {
  reading pg reader
  query pg "SELECT id FROM orders ORDER BY id"
  [[ $code -eq 0 && $(rows) -eq 500 && $err == *"500 rows shown; there are more."* ]] &&
    pass "500 of 10,000 rows, and the sentence" || fail "the row limit: exit $code, $(rows) rows: $err"
  query pg "SELECT id FROM orders ORDER BY id" --rows 10
  [[ $(rows) -eq 10 ]] || fail "--rows 10 gives $(rows) rows"
  query pg "SELECT id FROM orders ORDER BY id" --rows 10000
  [[ $(rows) -eq 500 ]] && pass "--rows lowers the owner's limit and never raises it" || fail "--rows 10000 gives $(rows) rows"
  mongo_database mg reader
  query mg '{"find":"orders"}'
  [[ $code -eq 0 && $(rows) -eq 500 && $err == *"500 rows shown; there are more."* ]] &&
    pass "500 of 10,000 documents, and the sentence" || fail "the row limit of MongoDB: exit $code, $(rows) rows: $err"
  remove_server pg mg
}

# Whether a command of the login `reader` runs on MongoDB.
mongo_active() {
  mongo_js <<'J' | tail -n 1
print(as("admin", "admin").getSiblingDB("admin").aggregate([{ $currentOp: { allUsers: true } },
  { $match: { active: true, ns: /^shop\./, "effectiveUsers.user": "reader" } }]).toArray().length);
J
}

# The plan's time limit through yard query: pg_sleep, since DO is a refused statement.
scenario_query_time_limit() {
  reading pg reader '.limits = {seconds: 2, rows: 500}'
  query pg "SELECT pg_sleep(60)"
  [[ $code -eq 1 && $err == *"Stopped after 2 seconds."* && $took -le 15 ]] &&
    pass "a statement is stopped at the owner's limit ($took s of 2 s, exit $code)" ||
    fail "the time limit: exit $code after $took s: $err"
  sleep 2
  none_active && pass "it is gone from pg_stat_activity" || fail "the stopped statement still runs"
  query pg "SELECT pg_sleep(60)" --timeout 500
  [[ $err == *"Stopped after 2 seconds."* ]] || fail "--timeout raised the owner's limit: $err"
  mongo_database mg reader '.limits = {seconds: 30, rows: 500}'
  query mg '{"aggregate":"orders","pipeline":[{"$lookup":{"from":"orders","pipeline":[],"as":"all"}},{"$unwind":"$all"},{"$group":{"_id":null,"n":{"$sum":1}}}],"cursor":{},"allowDiskUse":true}' --timeout 1
  [[ $code -eq 1 && $err == *"Stopped after 1 second."* && $took -le 15 ]] &&
    pass "a slow aggregate is stopped at the limit ($took s of 1 s)" || fail "the time limit of MongoDB: exit $code after $took s: $err"
  sleep 2
  [[ $(mongo_active) == 0 ]] && pass "it is gone from currentOp" || fail "the stopped aggregate still runs"
  remove_server pg mg
}

scenario_size_limits() {
  reading pg reader '.limits = {seconds: 30, rows: 10000}'
  query pg "SELECT repeat('x', 1000) FROM generate_series(1, 5000)"
  local bytes
  bytes="$(wc -c <"$work/out")"
  [[ $code -eq 0 && $err == *"Cut at 1 MB."* ]] && ((bytes <= 1100000 && bytes >= 900000)) &&
    pass "an answer is cut at 1 MB, and said" || fail "the size limit: exit $code, $bytes bytes: $err"
  query pg "SELECT repeat('y', 5000) AS v"
  local value
  value="$(printf '%s\n' "$out" | tail -n +2)"
  [[ $code -eq 0 && $value == "$(printf 'y%.0s' $(seq 1 2000))…" ]] && pass "a value is cut at 2,000 characters with …" ||
    fail "a long value: exit $code, ${#value} characters"
  remove_server pg
}

scenario_hidden_columns() {
  reading pg reader '.hide = ["email"]'
  gives pg "SELECT id, email FROM orders WHERE id = 1" $'1\t[hidden]' "a hidden column is printed as [hidden]"
  gives pg "SELECT email AS e FROM orders WHERE id = 1" person1@example.invalid \
    "under another name it is printed: hiding is no barrier, as the design says"
  mongo_database mg reader '.hide = ["email"]'
  query mg '{"find":"people"}'
  [[ $code -eq 0 && $out == *'[hidden]'* && $out != *nested@example* ]] && pass "a hidden field is hidden also inside a document" ||
    fail "a nested hidden field: exit $code: $out $err"
  remove_server pg mg
}

scenario_json() {
  reading pg reader
  gives pg "SELECT E'a\\tb\\nc\\\\', NULL" 'a\tb\nc\\'$'\t''\N' 'a tab, a line end, \ and no value are written as the design says'
  query pg "SELECT id, state FROM orders ORDER BY id LIMIT 3" --json
  [[ $code -eq 0 && $(printf '%s\n' "$out" | jq -c . | wc -l) -eq 3 &&
    $(printf '%s\n' "$out" | head -n 1 | jq -c .) == '{"id":"1","state":"done"}' ]] &&
    pass "--json is one object a line" || fail "--json: exit $code: $out $err"
  query pg "SELECT 1 AS n, NULL AS v" --json
  [[ $code -eq 0 ]] && jq -e '.n == "1" and .v == null' <<<"$out" >/dev/null &&
    pass "--json of Postgres gives strings and null" || fail "--json values: exit $code: $out $err"
  mongo_database mg reader
  query mg '{"find":"orders","filter":{"_id":1}}' --json
  [[ $code -eq 0 ]] && jq -e '._id == 1 and .state == "stuck"' <<<"$out" >/dev/null &&
    pass "--json of MongoDB is relaxed extended JSON" || fail "--json of MongoDB: exit $code: $out $err"
  query mg '{"find":"people","projection":{"contact":0}}'
  [[ $code -eq 0 && $out == $'_id\tname\textra\n1\tn\t\\N\n2\t\\N\tx' ]] &&
    pass "the columns of MongoDB are the keys of all rows, and a key that a row lacks is \\N" ||
    fail "the columns of MongoDB: exit $code: $out $err"
  remove_server mg
  code=0
  out="$(printf 'SELECT 7' | agent_yard query pg 2>"$work/err")" || code=$?
  [[ $code -eq 0 && $(printf '%s\n' "$out" | tail -n 1) == 7 ]] && pass "the statement comes from stdin when left out" ||
    fail "a statement from stdin: exit $code: $(redacted <"$work/err")"
  remove_server pg
}

# ---- certificates ---------------------------------------------------------------

# No login reaches the database, whatever the sentence.
no_login() { # name, part of the sentence, what
  local before
  before="$(logins postgres reader)"
  not_run "$1" "SELECT 1" "$2" "$3"
  [[ $(logins postgres reader) -eq $before ]] || fail "$3: a login reached the database"
}

scenario_ca() {
  reading pg reader
  gives pg "SELECT 1" 1 "rows over an RSA authority of the owner's file"
  [[ $(server_of pg | jq -r '.tls.ca.certificates') == 1 && $(servers_list) != *"BEGIN CERTIFICATE"* ]] &&
    pass "the list shows the CA's print and never its text" || fail "the list and the CA: $(server_of pg | jq -c .tls)"
  remove_server pg
}

# One certificate that must not pass, with a database that was never tried: what a failed check
# leaves on a row would else answer for the next.
bad_certificate() { # certificate, authority ('' for the usual roots), part of the sentence, what
  server_cert "$1"
  save_database pg postgres postgres reader "$2" <<<"$secret_reader"
  no_login pg "$3" "$4"
  remove_server pg
}

# Answers PostgreSQL's question for TLS with no, and keeps whatever is sent after that.
no_tls_py='
import socket
s = socket.create_server(("0.0.0.0", 5433))
while True:
    c = s.accept()[0]
    c.settimeout(20)
    try:
        c.recv(8)
        c.sendall(b"N")
        while True:
            data = c.recv(4096)
            if not data:
                break
            open("/tmp/sent-without-tls", "ab").write(data)
    except OSError:
        pass
    c.close()
'

scenario_wrong_certificate() {
  bad_certificate wrong-name ca-rsa "The certificate of postgres is for another name." "a certificate for another name gets no login"
  bad_certificate other ca-rsa "The certificate of postgres is not signed by the chosen authority." \
    "a certificate of another authority gets no login"
  bad_certificate selfsigned-ca ca-rsa "The certificate of postgres is not signed by the chosen authority." \
    "a stranger's self-signed authority gets no login, and the sentence is of the authority"
  bad_certificate selfsigned-ca selfsigned-ca "This certificate only" \
    "a self-signed certificate marked as an authority passes no CA file, and says what to use"
  bad_certificate postgres '' "The certificate of postgres is not signed by a known authority." "with the usual roots, a certificate of the owner's authority gets no login"
  server_cert postgres
  docker exec -d "$run_id-server" python3 -I -c "$no_tls_py"
  sleep 1
  save_database pg postgres server reader ca-rsa '.port = 5433' <<<"$secret_reader"
  not_run pg "SELECT 1" "server offers no TLS. Nothing was sent." "a database that offers no TLS is said"
  docker exec "$run_id-server" test ! -s /tmp/sent-without-tls || fail "bytes were sent to a database that offers no TLS"
  remove_server pg
}

pinned_print() { openssl x509 -in "$work/certs/$1.crt" -noout -fingerprint -sha256 | cut -d= -f2; }

pinned_database() { save_database "$1" postgres postgres reader '' '.tls = {mode: "pinned"}' <<<"$secret_reader"; }

# "This certificate only", accepted in the app by servers.accept_key.
accept_pinned() { # name, certificate
  local before shown
  before="$(logins postgres reader)"
  try_server "$1"
  shown="$(field_of "$1" '.host_key.offered.fingerprint // empty')"
  [[ ${shown^^} == "$(pinned_print "$2")" && $(logins postgres reader) -eq $before ]] ||
    fail "a new pinned certificate $2 shows '$shown', or a login was sent"
  jq -n --arg s "$session" --arg i "$(server_id "$1")" --arg f "$shown" '{session_id:$s,id:$i,fingerprint:$f}' |
    rpc servers.accept_key >/dev/null
}

scenario_pinned() {
  local certificate
  for certificate in selfsigned selfsigned-ca; do
    server_cert "$certificate"
    pinned_database pg
    no_login pg "" "before its certificate is accepted, $certificate gets no login"
    accept_pinned pg "$certificate"
    try_server pg
    [[ $(field_of pg .state) == ready && $(field_of pg .host_key.state) == accepted &&
      $(field_of pg .access.reads_only) == true ]] &&
      pass "$certificate: offered, accepted, and ready at the next Try" ||
      fail "$certificate after it was accepted: $(server_of pg | jq -c '{state, problem, host_key, access}')"
    gives pg "SELECT 1" 1 "an accepted certificate, $certificate, gives rows"
    remove_server pg
  done
  server_cert postgres
}

scenario_changed_certificate() {
  server_cert selfsigned
  pinned_database pg
  accept_pinned pg selfsigned
  gives pg "SELECT 1" 1 "the pinned certificate works before it changes"
  server_cert changed
  no_login pg "has changed." "a changed certificate gets no login"
  [[ $(field_of pg .host_key.state) == changed ]] || fail "host_key.state is $(field_of pg .host_key.state), not changed"
  server_cert postgres
  remove_server pg
}

# ---- without TLS, and through a server ------------------------------------------

# An SSH server of the agent, by key; its key is accepted as the app does it.
save_server_ssh() { # name, address
  jq -n --arg s "$session" --arg n "$1" --arg a "$2" \
    '{session_id:$s, server:{name:$n, protocol:"ssh", address:$a, user:"key", auth:"key_file", key_file:"/run/sy/keys/id_key"}}' |
    rpc servers.save >/dev/null
}
accepted_server() { # name, address
  save_server_ssh "$1" "$2"
  try_server "$1"
  jq -n --arg s "$session" --arg i "$(server_id "$1")" --arg f "$(field_of "$1" .host_key.offered.fingerprint)" \
    '{session_id:$s,id:$i,fingerprint:$f}' | rpc servers.accept_key >/dev/null
  try_server "$1"
  [[ $(field_of "$1" .state) == ready ]] || abort "the SSH server $1 is not ready: $(server_of "$1" | jq -c .problem)"
}

through_of() { printf '.through = "%s"' "$(server_id "$1")"; }
plain_through() { printf '%s | .tls = {mode: "none"}' "$(through_of "$1")"; }

scenario_no_tls() {
  local answer before
  answer="$(jq -n --arg s "$session" '{session_id:$s, server:{name:"direct", protocol:"postgres", address:"postgres",
    user:"reader", auth:"password", tls:{mode:"none"}}}' | rpc_code servers.save)"
  [[ $answer == -32602 ]] && pass "no certificate and no server on the way is refused at save" ||
    fail "a database with tls none and no through: $answer"
  accepted_server gate server
  save_database plain postgres postgres reader '' "$(plain_through gate)" <<<"$secret_reader"
  gives plain "SELECT 1" 1 "without TLS through an sshd, with SCRAM, rows come"
  local login
  for login in md5user clearuser; do
    local secret="secret_$login"
    save_database "$login" postgres postgres "$login" '' "$(plain_through gate)" <<<"${!secret}"
    before="$(logins postgres "$login")"
    not_run "$login" "SELECT 1" "asks for the password in the clear. Use a certificate." \
      "without TLS, $login is sent nothing"
    [[ $(logins postgres "$login") -eq $before ]] || fail "$login: a password reached the database"
    remove_server "$login"
  done
  remove_server plain gate
}

scenario_through_sshd() {
  accepted_server gate server
  reading pg reader "$(through_of gate)"
  gives pg "SELECT count(*) FROM orders" 10000 "rows through an sshd, with TLS inside"
  mongo_database mg reader "$(through_of gate)"
  query mg '{"count":"orders"}'
  [[ $code -eq 0 && $out == *10000* ]] && pass "MongoDB through an sshd" || fail "MongoDB through an sshd: $code: $err"
  [[ $(field_of gate .state) == ready && $(field_of gate .problem) == null ]] &&
    pass "ssh ran its LocalCommand beside the stream, and the server on the way stays ready" ||
    fail "the server on the way: $(server_of gate | jq -c '{state, problem}')"
  save_database wrong postgres postgres reader ca-rsa "$(through_of gate)" <<<"$secret_wrong"
  not_run wrong "SELECT 1" "The database refused the login." "behind an sshd, a refused login is the database's"
  remove_server wrong
  local answer
  answer="$(with_id gate | rpc_code servers.remove)"
  [[ $answer == -32005 ]] && pass "a server that a database goes through cannot be removed" ||
    fail "removing the server on the way: $answer"
  reading pg reader "$(through_of gate)" nowhere
  not_run pg "SELECT 1" "gate did not forward to nowhere:5432. It does not allow forwarding, or cannot reach it." \
    "an address the sshd cannot reach is said"
  remove_server pg mg gate
}

scenario_jump_unaccepted() {
  local before
  save_server_ssh unknown server
  reading pg reader "$(through_of unknown)"
  before="$(logins postgres reader)"
  query pg "SELECT 1"
  [[ $code -eq 255 && -z $out && $err == *"yard query: pg goes through unknown: "* ]] &&
    pass "a server whose key is not accepted stops the query with its own sentence" ||
    fail "through a server that was not accepted: exit $code: $err"
  [[ $(logins postgres reader) -eq $before ]] || fail "a login was sent through a server that was not accepted"
  remove_server pg unknown
}

scenario_no_forwarding() {
  accepted_server shut closed
  reading pg reader "$(through_of shut)"
  not_run pg "SELECT 1" "shut did not forward to postgres:5432. It does not allow forwarding, or cannot reach it." \
    "an sshd with AllowTcpForwarding no gives the sentence"
  remove_server pg shut
}

# ---- what ends a query ----------------------------------------------------------

# The process ids of the agent's computer, without the one that looks. A failed listing is a
# failure, and prints nothing that could be taken for an empty list.
agent_processes() {
  local listing
  if ! listing="$(in_agent python3 -I -c '
import glob, os
for path in glob.glob("/proc/[0-9]*"):
    pid = int(path[6:])
    try:
        words = open(path + "/cmdline", "rb").read().split(b"\0")
    except OSError:
        continue
    if pid != os.getpid() and words[0]:
        print(pid, b" ".join(words).decode("latin1")[:80])
')"; then
    fail "the processes of the agent's computer were not listed"
    return 1
  fi
  printf '%s\n' "$listing" | sort
}
# What runs now and did not run in the list given.
left_since() { # the list before
  local now
  now="$(agent_processes)" || return 1
  comm -13 <(printf '%s\n' "$1") <(printf '%s\n' "$now")
}
nothing_left() { # the list before
  local left
  left="$(left_since "$1")" || return 1
  [[ -z $left ]]
}
runs_of() { # pattern
  local now count status=0
  now="$(agent_processes)" || return 1
  count="$(printf '%s\n' "$now" | grep -cE -- "$1")" || status=$?
  if ((status > 1)); then
    fail "the search of the processes for $1 failed: exit $status"
    return 1
  fi
  echo "$count"
}
interrupt_query() {
  in_agent python3 -I -c '
import glob, os, signal
for path in glob.glob("/proc/[0-9]*"):
    try:
        words = open(path + "/cmdline", "rb").read().split(b"\0")
    except OSError:
        continue
    if words[0].endswith(b"/yard") and b"query" in words:
        os.kill(int(path[6:]), signal.SIGINT)
'
}
# Seconds until nothing of `reader` runs on postgres; at most the number given.
lives() {
  local started=$SECONDS
  while some_active; do
    ((SECONDS - started < $1)) || break
    sleep 0.5
  done
  echo $((SECONDS - started))
}

# name, what. The query is running; SIGINT ends it.
interrupted() {
  local running code=0 before
  before="$(agent_processes)" || abort "the processes of the agent's computer were not listed"
  agent_yard query "$1" "SELECT pg_sleep(97)" </dev/null >"$work/out" 2>"$work/err" &
  running=$!
  await 30 "the query to interrupt did not start" some_active
  interrupt_query
  wait "$running" || code=$?
  [[ $code -eq 255 && $(<"$work/err") == *"yard query: $1: Told to end."* ]] &&
    pass "SIGINT ends a query $2" || fail "SIGINT $2: exit $code: $(redacted <"$work/err")"
  sleep 1
  nothing_left "$before" && pass "nothing of yard or ssh is left after it, $2" ||
    fail "left after SIGINT $2: $(left_since "$before")"
}

scenario_interrupted() {
  local seconds running code=0 before logged
  reading pg reader '.limits = {seconds: 60, rows: 5}'
  interrupted pg "without a server on the way"
  seconds="$(lives 10)"
  ((seconds <= 5)) && pass "and the statement is cancelled on the database (${seconds} s)" ||
    fail "after SIGINT the statement still ran after $seconds s"
  remove_server pg

  accepted_server gate server
  reading pg reader "$(through_of gate) | .limits = {seconds: 20, rows: 5}"
  interrupted pg "through an sshd"
  # No CancelRequest is sent there: statement_timeout is what ends the statement.
  seconds="$(lives 40)"
  say "after SIGINT through an sshd the statement lived $seconds s more (limit 20 s)"
  ((seconds <= 21)) && none_active && pass "through an sshd statement_timeout ends what SIGINT left running" ||
    fail "through an sshd the statement lived $seconds s after SIGINT"
  remove_server pg gate

  aws_database rds sy-slow
  before="$(agent_processes)" || abort "the processes of the agent's computer were not listed"
  logged="$(logins postgres tokenuser)"
  agent_yard query rds "SELECT 1" </dev/null >"$work/out" 2>"$work/err" &
  running=$!
  await 30 "the slow aws did not start" slow_aws
  interrupt_query
  wait "$running" || code=$?
  sleep 1
  [[ $code -eq 255 && $(<"$work/err") == *"Told to end."* && $(logins postgres tokenuser) -eq $logged ]] &&
    nothing_left "$before" && pass "SIGINT while aws runs ends yard, and aws with what it started" ||
    fail "SIGINT while aws runs: exit $code: $(redacted <"$work/err"); left: $(left_since "$before")"
  remove_server rds
}
slow_aws() { (($(runs_of 'sleep 97') > 0)); }

scenario_stopped_through_sshd() {
  local seconds before
  accepted_server gate server
  reading pg reader "$(through_of gate) | .limits = {seconds: 5, rows: 5}"
  before="$(agent_processes)" || abort "the processes of the agent's computer were not listed"
  query pg "SELECT pg_sleep(60)"
  [[ $code -eq 1 && $err == *"Stopped after 5 seconds."* && $took -le 20 ]] &&
    pass "through an sshd a statement is stopped at the limit ($took s of 5 s)" ||
    fail "the time limit through an sshd: exit $code after $took s: $err"
  seconds="$(lives 30)"
  say "stopped at the limit through an sshd, the statement lived $seconds s after yard answered"
  ((seconds <= 2)) && pass "statement_timeout has ended it, though no cancel is sent there" ||
    fail "the stopped statement lived $seconds s after yard answered"
  nothing_left "$before" && pass "no ssh of it is left" || fail "left after the limit: $(left_since "$before")"
  remove_server pg gate
}

# ---- who gets the password ------------------------------------------------------

scenario_no_secret_anywhere() {
  local i running found=""
  # Positive controls: a process of each computer with a marker in its environment is found.
  docker exec -d -e SY_MARK=a-marker-in-the-environment "$run_id-agent" sleep 30
  docker exec -d -e SY_MARK=a-marker-in-the-core "$run_id-core" sleep 30
  sleep 1
  processes_hold agent <<<a-marker-in-the-environment ||
    abort "the search of the processes of the agent's computer does not find an environment variable"
  processes_hold core <<<a-marker-in-the-core ||
    abort "the search of the processes of Core does not find an environment variable"

  accepted_server gate server
  reading pg reader "$(through_of gate)"
  # Positive control: the key store holds the password of a database that is saved.
  files_hold core /run/sy-secrets <<<"$secrets" || abort "the key store holds no password"
  # The processes of the agent's computer while its query runs.
  agent_yard query pg "SELECT pg_sleep(20)" </dev/null >"$work/out" 2>&1 &
  running=$!
  await 30 "the slow query did not start" some_active
  for i in $(seq 1 10); do
    if processes_hold agent <<<"$secrets"; then found="a command line or environment of the agent's computer"; fi
  done
  wait "$running" || fail "the slow query ended with $?"
  if secret_in "$work/out"; then found="the output of yard query"; fi

  # The processes of Core while a server is tried: until the try ends, and at least once.
  try_server pg &
  running=$!
  while :; do
    if processes_hold core <<<"$secrets"; then found="a command line or environment of Core during a try"; fi
    kill -0 "$running" 2>/dev/null || break
  done
  wait "$running" || fail "the try of a database through a server ended with $?"

  search_for_secrets
  if [[ -n $found ]]; then
    fail "a password is in $found"
  else
    pass "no password in a command line or environment of Core or the agent's computer, while a query runs or a try does"
  fi
  remove_server pg gate
}

scenario_wrong_password() {
  local before i
  save_database pg postgres postgres reader ca-rsa <<<"$secret_wrong"
  before="$(logins postgres reader)"
  for i in $(seq 1 10); do
    query pg "SELECT 1"
    [[ $code -eq 255 ]] || fail "try $i with a wrong password: exit $code: $err"
  done
  (($(logins postgres reader) == before + 1)) && pass "ten tries with a wrong password are one failed login" ||
    fail "ten tries with a wrong password are $(($(logins postgres reader) - before)) logins"
  [[ $(field_of pg .problem.text) == "The database refused the login." ]] || fail "the problem: $(field_of pg .problem.text)"
  [[ $(secret_by_hand pg) == -32004 ]] || fail "after a refused login the password is still handed out"
  remove_server pg
}

# `slow` is checked against an LDAP server that takes the connection and never answers, so the
# login never finishes and `yard` ends it at its own time limit.
scenario_unfinished() {
  local i
  docker exec -d "$run_id-server" python3 -I -c '
import socket, time
s = socket.create_server(("0.0.0.0", 3890))
held = []
while True:
    held.append(s.accept())'
  sleep 1
  reading pg slow '.limits = {seconds: 2, rows: 5}'
  for i in 1 2 3; do
    query pg "SELECT 1"
    [[ $code -eq 255 ]] || fail "login $i that never finishes: exit $code: $err"
  done
  query pg "SELECT 1"
  [[ $code -eq 255 && $(field_of pg .problem.text) == "Three logins in a row did not finish." && $(secret_by_hand pg) == -32004 ]] &&
    pass "after three logins that never finished the password is held back" ||
    fail "after three unfinished logins: $(server_of pg | jq -c '{state, problem}'): $err"
  remove_server pg
}

# ---- what somebody can ask Core by hand, as `yard` asks it ----------------------

new_attempt() { head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n'; }
revision_of() { field_of "$1" .revision; }
call_of() { jq -n --arg s "$session" --arg i "$(server_id "$1")" --argjson r "$(revision_of "$1")" --arg a "$2" \
  '{session_id:$s,id:$i,revision:$r,attempt:$a,asked:"postgres"}'; } # name, attempt

ask_secret() { # name, attempt: the error's code, or `given`; the secret is printed nowhere
  local answer
  answer="$(call_of "$1" "$2" | jq 'del(.asked) | .prompt = "postgres"' | rpc_code servers.secret)"
  [[ $answer == -* ]] && echo "$answer" || echo given
}

# The most that can be done by hand: the server's certificate shown first, then the question.
show_certificate() { # name, attempt
  call_of "$1" "$2" | jq --arg k "$(openssl x509 -in "$work/certs/postgres.crt" -outform DER | base64 -w0)" \
    '. + {key_type:"x509", key:$k, trust:"authority"}' | rpc_code servers.host_key >/dev/null
}
secret_by_hand() { # name
  local attempt
  attempt="$(new_attempt)"
  show_certificate "$1" "$attempt"
  ask_secret "$1" "$attempt"
}

scenario_attempt() {
  local attempt first second
  reading pg reader
  [[ $(ask_secret pg "$(new_attempt)") == -32004 ]] || fail "a secret was given in an attempt that showed no certificate"
  attempt="$(new_attempt)"
  call_of pg "$attempt" | rpc servers.host_key | jq -e '.lines | length == 1 and (.[0] | startswith("postgres x509-ca "))' \
    >/dev/null || fail "host_key without a key does not give the authority"
  show_certificate pg "$attempt"
  first="$(ask_secret pg "$attempt")"
  second="$(ask_secret pg "$attempt")"
  [[ $first == given && $second == -32004 ]] && pass "a secret goes out only after the certificate, once in an attempt" ||
    fail "after the certificate, servers.secret answers $first and then $second"
  remove_server pg
}

scenario_changed_tls_ends_query() {
  local running code=0 started
  reading pg reader '.limits = {seconds: 120, rows: 5}'
  agent_yard query pg "SELECT pg_sleep(100)" </dev/null >/dev/null 2>"$work/err" &
  running=$!
  sleep 5
  [[ $(active_on_postgres) == 1 ]] || abort "the slow query did not start: $(redacted <"$work/err")"
  started=$SECONDS
  save_database pg postgres postgres reader '' '.tls = {mode: "public"} | .limits = {seconds: 120, rows: 5}' </dev/null
  wait "$running" || code=$?
  ((code != 0 && SECONDS - started <= 30)) && pass "a changed tls ends a running query after $((SECONDS - started)) s" ||
    fail "after tls changed, the query ended with $code after $((SECONDS - started)) s"
  sleep 2
  none_active || fail "the query of a changed database still runs on the database"
  remove_server pg
}

# ---- the life of the agent ------------------------------------------------------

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

core_is_back() { in_core sh -c '[ ! -e ~/restart ]' && in_core python3 -I -c "$rpc_py" system.ping </dev/null >/dev/null 2>&1; }
# Core ends and starts again in its container, so that the key store, in memory, stays.
restart_core() {
  in_core sh -c 'touch ~/restart && kill "$(cat ~/core.pid)"'
  await 90 "Core did not come back" core_is_back
}
entries() { in_core sh -c 'ls /run/sy-secrets | wc -l'; }

scenario_review_and_back() {
  local before
  reading pg reader
  before="$(entries)"
  set_session_state review
  restart_core
  sleep 3 # the start's clearing runs beside the first requests
  [[ $(entries) == "$before" ]] || fail "an agent in review lost passwords: $before entries, now $(entries)"
  query pg "SELECT 1"
  [[ $code -eq 255 ]] || fail "an agent in review queries: exit $code"
  set_session_state running
  gives pg "SELECT 1" 1 "from review back to work the password is still there, and logs in"
  remove_server pg
}

# Last: the session is over after it.
scenario_finished_agent() {
  local list
  reading pg reader
  try_server pg
  # Before the discard, or the check after it means nothing: the password is there and was checked.
  [[ $(field_of pg .state) == ready && $(field_of pg .has_secret) == true && $(field_of pg .access.reads_only) == true ]] ||
    abort "before the discard: $(server_of pg | jq -c '{state, has_secret, access}')"
  jq -n --arg id "$session" '{id:$id}' | rpc sessions.discard >/dev/null
  sleep 2
  list="$(servers_list)"
  if ! files_hold core /run/sy-secrets <<<"$secrets" &&
    jq -e '.usable == false and (.servers | length > 0 and all(.has_secret == false and .access == null))' <<<"$list" >/dev/null; then
    pass "a finished agent keeps its list, and loses its passwords and what was checked"
  else
    fail "a finished agent: $(jq -c '{usable, servers: [.servers[] | {has_secret, access}]}' <<<"$list")"
  fi
}

# ---- the AWS login, with the stand-in `aws` -------------------------------------

aws_database() { # name, profile, [change]
  save_database "$1" postgres postgres tokenuser ca-rsa \
    ".auth = \"aws_sso\" | .aws = {profile: \"$2\", region: \"eu-central-1\"} | ${3:-.}" </dev/null
}

scenario_aws_token() {
  local before asked
  in_agent rm -f /tmp/aws-args
  aws_database rds sy-sso
  gives rds "SELECT current_user" tokenuser "the token of the stand-in aws is the password of the login"
  asked="$(in_agent grep -a 'generate-db-auth-token' /tmp/aws-args || true)"
  [[ $asked == *"--hostname postgres "* && $asked == *"--port 5432 "* && $asked == *"--username tokenuser "* &&
    $asked == *"--region eu-central-1 "* && $asked == *"--profile sy-sso "* ]] &&
    pass "aws is asked for the token with the database's address, port, user, region and profile" ||
    fail "aws was asked: $asked"
  # Another certificate: the token is made, and nothing reaches the database.
  server_cert other
  before="$(logins postgres tokenuser)"
  not_run rds "SELECT 1" "not signed by the chosen authority" "without a verified certificate the token is not sent"
  [[ $(logins postgres tokenuser) -eq $before ]] || fail "the token reached a database that was not verified"
  server_cert postgres
  remove_server rds
}

scenario_aws_expired() {
  local before row profile sentence
  before="$(logins postgres tokenuser)"
  for row in "sy-expired|has expired. Run \`aws sso login --profile sy-expired\`" "sy-role|sy-role is not an SSO profile" \
    "sy-keys|sy-keys is not an SSO profile" \
    "sy-norole|sy-norole is not an SSO profile"; do
    profile="${row%%|*}" sentence="${row#*|}"
    aws_database rds "$profile"
    not_run rds "SELECT 1" "$sentence" "the profile $profile gives its sentence"
    [[ $(field_of rds .state) == unreachable ]] || fail "$profile: the state is $(field_of rds .state), not unreachable"
    remove_server rds
  done
  [[ $(logins postgres tokenuser) -eq $before ]] || fail "a login was sent without a token"
}

# ---- a host ---------------------------------------------------------------------

host_connected() { [[ $(rpc hosts.list </dev/null | jq -r '.[] | select(.name == "box") | .status') == connected ]]; }
box_yard() { # session, arguments of yard
  local id=$1
  shift
  docker exec -i --user key -e HOME=/home/key -e "SWITCHYARD_SESSION_ID=$id" \
    -e SWITCHYARD_SOCKET=/home/key/run/switchyard-runner/agent.sock "$run_id-box" timeout 120 /home/key/.local/bin/yard "$@"
}

scenario_host() {
  local far code=0 out err before running found=""
  docker cp "$work/bin/switchyard-runner" "$run_id-box:/opt/sy/switchyard-runner" >/dev/null
  # What `yard host add` would put there: the Runner, called `yard` too, and the hash of the link
  # key. There is no systemd in a container, so the Runner is started by hand.
  printf '%s' "$secret_link" | sha256sum | cut -d' ' -f1 | in_root box sh -c 'set -eu
    install -d -o key -g key /home/key/.local /home/key/.local/bin /home/key/.local/share /home/key/.local/share/switchyard
    install -d -m 700 -o key -g key /home/key/run
    ln -sf /opt/sy/switchyard-runner /home/key/.local/bin/switchyard-runner
    ln -sf /opt/sy/switchyard-runner /home/key/.local/bin/yard
    cat >/home/key/.local/share/switchyard/runner-link.hash
    chown key: /home/key/.local/share/switchyard/runner-link.hash
    printf "#!/bin/sh\n[ \"\$1\" = --version ] && { echo \"2.1.300 (Claude Code)\"; exit 0; }\nexec sleep infinity\n" >/home/key/fake-agent
    chmod 755 /home/key/fake-agent'
  docker exec -d --user key -e HOME=/home/key -e XDG_RUNTIME_DIR=/home/key/run "$run_id-box" \
    /home/key/.local/bin/switchyard-runner serve
  printf '%s' "$secret_link" | jq -Rs '{name:"box", ssh_target:"key@box", link_key:.}' | rpc hosts.add >/dev/null
  await 90 "the host did not connect" host_connected
  rpc hosts.add >/dev/null <<<'{"name":"box","ssh_target":"key@box","claude_path":"/home/key/fake-agent"}'
  start_agent '{"workspace":{"kind":"scratch"},"host":"box"}'
  far=$started_session
  save_database far postgres postgres reader ca-rsa . "$far" <<<"$secret_reader"
  out="$(box_yard "$far" query far "SELECT count(*) FROM orders" 2>"$work/err")" || code=$?
  [[ $code -eq 0 && $(printf '%s\n' "$out" | tail -n 1) == 10000 ]] &&
    pass "an agent on a host reads the same database, through the link" ||
    fail "yard query on the host: exit $code: $(redacted <"$work/err")"
  # The session of this computer: its database answers here, and is not answered over the link.
  save_database home postgres postgres reader ca-rsa . "$session" <<<"$secret_reader"
  gives home "SELECT 1" 1 "the session of this computer answers from the agent's computer"
  before="$(logins postgres reader)"
  code=0
  out="$(box_yard "$session" query home "SELECT 1" 2>"$work/err")" || code=$?
  err="$(redacted <"$work/err")"
  if [[ $code -eq 255 && -z $out && $err == "yard query: session not found" ]] && (($(logins postgres reader) == before)); then
    pass "over the link of a host, a session of this computer is not answered, and no login is sent"
  else
    fail "over the link of a host, a session of this computer: exit $code, output '${out:0:200}': $err"
  fi
  remove_server home

  # The other way round: a program on the computer where Switchyard runs may ask Switchyard
  # directly, as the app does (docs/servers.md, "What this does not protect"). So the host's
  # session asked from this computer is answered: this states that limit, it is not a failure.
  code=0
  out="$(agent_yard_as "$far" query far "SELECT 1" 2>"$work/err")" || code=$?
  err="$(redacted <"$work/err")"
  if [[ $code -eq 0 && $(printf '%s\n' "$out" | tail -n 1) == 1 ]]; then
    pass "DOES NOT HOLD: the host's session asked from the computer where Switchyard runs is answered (docs/servers.md)"
  else
    fail "the host's session asked from this computer: exit $code, output '${out:0:200}': $err"
  fi

  # The processes of the host while its query runs, and until it ends.
  docker exec -d --user key -e SY_MARK=a-marker-on-the-host "$run_id-box" sleep 30
  sleep 1
  processes_hold box <<<a-marker-on-the-host || abort "the search of the processes of the host does not find an environment variable"
  box_yard "$far" query far "SELECT pg_sleep(5)" >/dev/null 2>&1 &
  running=$!
  await 30 "the slow query on the host did not start" some_active
  while :; do
    if processes_hold box <<<"$secrets"; then found="a command line or environment of the host"; fi
    kill -0 "$running" 2>/dev/null || break
  done
  wait "$running" || fail "the slow query on the host ended with $?"
  [[ -z $found ]] || fail "a password is in $found"

  # Its password would else still be in the key store when the last scenario looks there.
  session="$far" remove_server far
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

# After everything else: the passwords of saved connections stay in the key store.
scenario_routine() {
  local had=$failures name
  for name in books other; do
    jq -n --arg n "$name" --arg p "$secret_reader" --rawfile ca "$work/certs/ca-rsa.crt" \
      '{server:{name:$n, protocol:"postgres", address:"postgres", user:"reader", auth:"password",
        database:"shop", tls:{mode:"ca", ca:$ca}, ca_name:"ca-rsa.crt"}, secret:$p}' |
      rpc saved_servers.save >/dev/null
  done
  jq -n '{server:{name:"gate", protocol:"ssh", address:"server", user:"key", auth:"key_file", key_file:"/run/sy/keys/id_key"}}' |
    rpc saved_servers.save >/dev/null
  for name in books other gate; do try_saved "$name"; done
  routine_runs "$(saved_id gate)" "$(saved_id books)"
  yard_does connect gate -- 'echo ok'
  [[ $code -eq 0 && $out == ok ]] || fail "a routine's agent, yard connect gate: exit $code: $err"
  query books "SELECT count(*) FROM orders WHERE state = 'stuck'"
  [[ $code -eq 0 && $out == *1000* ]] || fail "a routine's agent, yard query books: exit $code: $out $err"
  query other "SELECT 1"
  [[ $code -ne 0 && -z $out && $err == *"no server named other"* ]] ||
    fail "a connection that the routine does not have: exit $code: $err"
  ((failures > had)) || pass "a routine's agent runs a command and a query with nobody present, and a third connection is refused by name"
}

part_two() {
  start_computers
  make_part_two_data
  scenario_agent
  scenario_capability
  scenario_reads_only
  scenario_can_write
  scenario_findings
  scenario_no_access_control
  scenario_public_schema
  scenario_refused_statements
  scenario_row_limit
  scenario_query_time_limit
  scenario_size_limits
  scenario_hidden_columns
  scenario_json
  scenario_ca
  scenario_wrong_certificate
  scenario_pinned
  scenario_changed_certificate
  scenario_no_tls
  scenario_through_sshd
  scenario_jump_unaccepted
  scenario_no_forwarding
  scenario_stopped_through_sshd
  scenario_interrupted
  scenario_no_secret_anywhere
  scenario_attempt
  scenario_changed_tls_ends_query
  scenario_wrong_password
  scenario_unfinished
  scenario_aws_token
  scenario_aws_expired
  scenario_host
  scenario_review_and_back
  search_for_secrets
  scenario_finished_agent
  scenario_routine
}

main() {
  local server
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  trap 'exit 1' PIPE
  umask 077
  work="$(mktemp -d /tmp/sy-database.XXXXXX)"
  run_id="sy-database-real-$(tr -d - </proc/sys/kernel/random/uuid | head -c 8)"
  [[ -n $databases_only ]] || build_programs
  make_passwords
  start_containers
  make_postgres postgres
  make_postgres postgres14
  write_passfile
  make_mongo

  for server in postgres postgres14; do
    scenario_read_only "$server"
    scenario_protocol "$server"
    scenario_time_limit "$server"
    scenario_does_not_hold "$server"
  done
  scenario_maintain
  scenario_public_and_set_role
  scenario_mongo
  [[ -z $databases_only ]] || return 0
  part_two
}

main
