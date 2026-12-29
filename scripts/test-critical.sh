#!/usr/bin/env bash
#
# The Rust tests that every pull request has to pass: how agents start and what they report, what
# keeps secrets, what keeps an agent's work. Everything else runs in full.yml, which the owner
# starts by hand.
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: scripts/test-critical.sh [--no-run]

--no-run only builds the tests, to keep them in a cache.
A named test that no longer exists fails the run, so a rename cannot drop it silently.
Exit codes: 0 passed, 1 failed or missing, 2 usage error
USAGE
}
run=true
case "${1:-}" in
    "") ;;
    --no-run) run=false ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Built first and one after the other; then the tests, which mostly wait, run at the same time.
cargo test --no-run -p switchyard-store -p switchyard-secrets
cargo test --no-run -p switchyard-core --test launch --test engine --test direct --test questions --test connectors --test finish_ignored --test switch --test direct_remote
cargo test --no-run -p switchyard-intake --test check
cargo test --no-run -p yard --test cli --test run --test hook
$run || exit 0

logs="$(mktemp -d)"
trap 'rm -rf "$logs"' EXIT
names=() pids=()
start() {
    local name=$1
    shift
    "$@" >"$logs/$name" 2>&1 &
    names+=("$name") pids+=("$!")
}

# named PACKAGE TEST_FILE NAME...: exactly these tests of a slow file.
named() {
    local package=$1 file=$2 out="$logs/$2.out"
    shift 2
    cargo test -p "$package" --test "$file" -- --exact "$@" | tee "$out" || return 1
    if ! grep -q "^test result: ok. $# passed" "$out"; then
        echo "test-critical.sh: $file did not run all $# named tests; was one renamed?" >&2
        return 1
    fi
}

# The database, the secrets, and what an agent is started with.
start store-and-secrets cargo test -p switchyard-store -p switchyard-secrets
# A rename of this one is not to go unseen among all the others.
start store-numbers named switchyard-store store an_old_database_keeps_its_numbers
start launch cargo test -p switchyard-core --test launch
# What an agent asks, and that only the owner's click answers it.
start questions cargo test -p switchyard-core --test questions
start hook cargo test -p yard --test hook
# Removing a copy takes nothing with it that exists only there.
start finish-ignored cargo test -p switchyard-core --test finish_ignored

start engine named switchyard-core engine \
    connector_tokens_are_stored_but_never_returned \
    worktree_sessions_get_a_branch_and_a_diff \
    a_worktree_agent_that_ran_must_be_finished_not_discarded \
    removing_never_touches_the_worktree_the_branch_or_the_repository \
    an_agent_whose_terminal_dies_is_resumed_with_the_same_conversation \
    restart_resumes_lost_agents_and_fails_interrupted_preparations \
    a_lost_conversation_is_never_silently_replaced_by_a_fresh_agent

# Connecting a service: nothing half saved, no token told or carried elsewhere.
start connectors named switchyard-core connectors \
    connect_checks_the_login_then_saves_token_site_and_email_together \
    a_refused_login_changes_nothing \
    a_connection_that_closes_during_the_check_saves_nothing \
    a_token_that_cannot_be_stored_leaves_everything_as_it_was \
    a_poll_with_the_old_token_does_not_mark_the_new_one_as_refused \
    no_token_is_in_an_answer_an_event_or_a_file_of_core

# Switching the engine: one engine at a time, the owner's choice only, nothing of the history lost.
start switch named switchyard-core switch \
    the_old_one_is_gone_before_the_new_one_starts \
    an_agents_process_is_refused \
    there_and_back_resumes_the_old_conversation_with_only_what_is_new

start direct-remote named switchyard-core direct_remote \
    an_agent_on_a_host_switches_and_its_history_stays_there

start check named switchyard-intake check \
    a_redirect_to_another_host_is_not_followed

start direct named switchyard-core direct \
    second_claim_conflicts_and_take_over_stops_the_first \
    claim_result_never_reaches_the_log \
    core_restart_adopts_a_live_run_and_keeps_state \
    quitting_stops_every_agent_and_the_next_start_brings_them_back \
    every_agent_comes_back_after_a_reboot \
    an_agent_that_does_not_stop_is_not_finished \
    finishing_stops_the_agent_first_and_one_that_does_not_stop_keeps_its_folder \
    an_agent_that_ends_by_itself_is_done_or_failed

start cli named yard cli \
    hook_event_never_fails_the_agent \
    a_waiting_hook_prints_nothing_unless_it_is_given_an_answer \
    creds_aws_failures_leave_stdout_empty_and_stderr_free_of_secrets \
    connector_set_reads_the_token_from_stdin_and_never_from_argv

start run named yard run \
    closing_the_pty_stops_child_and_reports_terminal_closed \
    child_that_ignores_term_is_killed_after_the_limit \
    child_gets_the_environment_of_its_terminal_and_what_core_adds \
    core_going_away_keeps_child_and_adopts_again \
    nothing_secret_in_argv_or_stderr \
    orphan_left_by_child_is_killed

failed=0
# The packages build the remote helper for Linux on a Mac too, without a C compiler for it.
if ! crates="$(cargo tree --locked -p switchyard-runner -e normal,build --target x86_64-unknown-linux-musl --prefix none)"; then
    failed=1
elif grep '^cc v' <<<"$crates"; then
    echo "== runner: FAILED: a dependency of switchyard-runner needs a C compiler (cargo tree -i cc)"
    failed=1
fi
for i in "${!pids[@]}"; do
    if wait "${pids[i]}"; then result=passed; else result=FAILED failed=1; fi
    echo "== ${names[i]}: $result"
    if [[ $result == passed ]]; then grep '^test result' "${logs}/${names[i]}"; else cat "${logs}/${names[i]}"; fi
done
exit "$failed"
