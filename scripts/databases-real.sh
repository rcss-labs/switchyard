#!/usr/bin/env bash
# Switchyard's read-only database login against real databases: PostgreSQL (the newest and 14)
# and MongoDB. Every part is a container on a Docker network without a way out; the passwords
# and certificates are made for the run and die with the containers.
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
usage: scripts/databases-real.sh --databases-only | -h|--help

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

  --databases-only  the databases alone. The part through Core and \`yard query\` is not written
                    yet, so without it nothing is run.

The containers, the network, the images' tags and the temporary folder are removed at the end,
also after a failure or Ctrl-C. Docker's build cache and the pinned images stay. The images are
fetched and built before the test; the test itself reaches nothing outside.

Needs Linux, Docker and openssl.

Exit codes: 0 all passed, 1 a check failed, 2 usage, 3 cannot run here, 130 interrupted.
U
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  --databases-only) ;;
  '') echo "databases-real: the part through Core is not written yet; use --databases-only" >&2; exit 3 ;;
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

# A reader that went away (`| tee` and Ctrl-C) must not stop the cleanup at its first line.
say() { echo "databases-real: $1" || true; }
pass() { say "PASS: $1"; passes=$((passes + 1)); }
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
  for name in postgres postgres14 mongo; do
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
  for name in postgres postgres14 mongo; do docker image rm "$run_id-$name" >/dev/null 2>&1 || true; done
  if ! left="$(docker ps -a --format '{{.Names}}' --filter "label=sy-database-run=$run_id" &&
    docker network ls --format '{{.Name}}' --filter "name=^$run_id\$" &&
    docker image ls --format '{{.Repository}}' --filter "reference=$run_id-*")"; then
    fail "Docker did not say what is left of this run"
    return 1
  fi
  if [[ -n $left ]]; then
    fail "left in Docker: ${left//$'\n'/ }"
    return 1
  fi
  say "PASS: no container, network or image tag of this run is left"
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
  local tool
  [[ "$(uname -s)" == Linux ]] || die "needs Linux" 3
  for tool in docker openssl; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is required" 3
  done
  docker info >/dev/null 2>&1 || die "Docker is not available" 3
}

# ---- the containers -------------------------------------------------------------

# Made on the host, kept in variables of this shell and given to the containers in files or on
# their standard input: in no argument and no environment.
make_passwords() {
  local name
  for name in admin reader writer sleeper; do
    printf -v "secret_$name" '%s' "$(head -c 18 /dev/urandom | base64 | tr '+/' 'xy')"
  done
  # shellcheck disable=SC2154 # set by the printf -v above.
  secrets="$(printf '%s\n' "$secret_admin" "$secret_reader" "$secret_writer" "$secret_sleeper")"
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
  if [[ $1 == mongo ]]; then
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
  docker build -q "${label[@]}" -t "$run_id-postgres" -f "$root/scripts/databases-real/Dockerfile.postgres" \
    "$root/scripts/databases-real" >/dev/null || abort "the image of PostgreSQL did not build"
  docker build -q "${label[@]}" -t "$run_id-postgres14" --build-arg "IMAGE=$postgres14_image" \
    -f "$root/scripts/databases-real/Dockerfile.postgres" "$root/scripts/databases-real" >/dev/null ||
    abort "the image of PostgreSQL 14 did not build"
  docker build -q "${label[@]}" -t "$run_id-mongo" -f "$root/scripts/databases-real/Dockerfile.mongo" \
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
const reader = as("reader", "shop"), writer = as("writer", "shop"), admin = as("admin", "admin");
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

main() {
  local server
  require_tools
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  trap 'exit 1' PIPE
  umask 077
  work="$(mktemp -d /tmp/sy-database.XXXXXX)"
  run_id="sy-database-real-$(tr -d - </proc/sys/kernel/random/uuid | head -c 8)"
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
}

main
