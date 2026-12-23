#!/usr/bin/env bash
#
# The Rust tests that every pull request has to pass: what decides, what keeps secrets, what keeps
# an agent's work. Everything else runs in full.yml, which the owner starts by hand.
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: scripts/test-critical.sh [--policies-only]

  --policies-only  Only the policy and sandbox rules (what CI runs on a Mac)

A named test that no longer exists fails the run, so a rename cannot drop it silently.
Exit codes: 0 passed, 1 failed or missing, 2 usage error
USAGE
}
policies_only=false
case "${1:-}" in
    "") ;;
    --policies-only) policies_only=true ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
esac
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# What an agent may do, and the sandbox around it.
cargo test -p switchyard-policies
if $policies_only; then exit 0; fi

# Built first and one after the other; then the tests, which mostly wait, run at the same time.
cargo test --no-run -p switchyard-store -p switchyard-secrets
cargo test --no-run -p switchyard-core --test folders --test engine --test direct
cargo test --no-run -p yard --test cli --test run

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

# The database, the secrets, and the folders that the owner opens.
start store-and-secrets cargo test -p switchyard-store -p switchyard-secrets
start folders cargo test -p switchyard-core --test folders

start engine named switchyard-core engine \
    claude_is_launched_with_the_policy_arguments_and_repository_hooks_need_consent \
    the_plan_gate_stays_closed_until_the_plan_is_approved \
    codex_plans_with_a_read_only_profile_until_the_plan_is_approved \
    each_agent_gets_its_own_socket_that_serves_only_its_own_hooks_and_credentials \
    credential_calls_check_session_binding_and_policy \
    the_agent_environment_has_no_aws_variables_or_personal_tokens \
    the_agent_never_inherits_the_owners_git_credentials \
    one_sessions_environment_is_not_visible_from_another \
    connector_tokens_are_stored_but_never_returned \
    a_push_is_judged_against_the_url_recorded_at_creation \
    compound_commands_list_every_gated_part_and_one_approval_covers_exactly_those \
    session_grants_are_exact_for_local_commands_and_always_is_refused_for_them \
    running_outside_the_sandbox_is_never_allowed_for_codex \
    text_that_contains_to_host_never_opens_that_host \
    a_repository_needing_consent_never_reaches_the_trust_dialog \
    consent_to_repository_hooks_is_asked_for_and_ends_when_the_hooks_change \
    a_scratch_repository_never_starts_with_settings_from_elsewhere \
    worktree_sessions_get_a_branch_and_a_diff \
    a_worktree_agent_that_ran_must_be_finished_not_discarded \
    removing_never_touches_the_worktree_the_branch_or_the_repository \
    an_agent_whose_terminal_dies_is_resumed_with_the_same_conversation \
    restart_resumes_lost_agents_and_fails_interrupted_preparations \
    a_lost_conversation_is_never_silently_replaced_by_a_fresh_agent

start direct named switchyard-core direct \
    second_claim_conflicts_and_take_over_stops_the_first \
    claim_is_not_served_on_agent_sockets \
    claim_from_a_process_under_an_agent_is_refused \
    claim_result_never_reaches_the_log \
    an_agent_decides_and_changes_nothing_on_the_owners_socket \
    an_agent_cannot_speak_for_another_one_on_its_socket \
    only_the_sessions_own_socket_waits_on_its_approvals \
    allow_once_answers_exactly_one_call \
    one_answer_never_allows_two_identical_calls_that_wait \
    an_answer_is_for_the_whole_call_not_for_the_text_shown \
    plan_approval_restarts_with_prompt_and_opens_the_gate_first \
    core_restart_adopts_a_live_run_and_keeps_state \
    quitting_stops_every_agent_and_the_next_start_brings_them_back \
    every_agent_comes_back_after_a_reboot \
    an_agent_that_does_not_stop_is_not_finished \
    finishing_stops_the_agent_first_and_one_that_does_not_stop_keeps_its_folder \
    an_agent_that_ends_by_itself_is_done_or_failed

start cli named yard cli \
    hook_check_maps_each_verdict_and_sends_the_right_request \
    hook_check_denies_bad_stdin_without_calling_core \
    hook_check_denies_garbage_from_core \
    hook_check_denies_when_core_is_unreachable \
    hook_check_denies_when_core_times_out \
    hook_check_denies_without_a_session \
    codex_hook_check_allows_silently_denies_asks_and_exits_2_on_every_error \
    codex_check_waits_then_allows_or_denies_with_note \
    an_allow_found_after_the_limit_is_a_denial \
    permission_hook_returns_app_decision \
    approve_always_needs_a_terminal \
    creds_aws_failures_leave_stdout_empty_and_stderr_free_of_secrets \
    connector_set_reads_the_token_from_stdin_and_never_from_argv

start run named yard run \
    closing_the_pty_stops_child_and_reports_terminal_closed \
    child_that_ignores_term_is_killed_after_the_limit \
    child_gets_only_core_env_plus_terminal_vars \
    core_going_away_keeps_child_and_adopts_again \
    nothing_secret_in_argv_or_stderr \
    orphan_left_by_child_is_killed

failed=0
for i in "${!pids[@]}"; do
    if wait "${pids[i]}"; then result=passed; else result=FAILED failed=1; fi
    echo "== ${names[i]}: $result"
    if [[ $result == passed ]]; then grep '^test result' "${logs}/${names[i]}"; else cat "${logs}/${names[i]}"; fi
done
exit "$failed"
