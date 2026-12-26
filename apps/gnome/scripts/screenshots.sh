#!/usr/bin/env bash
# Takes Xvfb screenshots of every screen, in light and dark, against the fake Core.
# Runs inside the toolchain image after `cargo build`:
#   cargo build --workspace --features switchyard-app-core/testing   (the fake Core is behind a feature)
#   scripts/dev-run.sh ./scripts/screenshots.sh OUTDIR
# SIZE=WIDTHxHEIGHT sets the screen and window (default 1440x900), SCALE=2 doubles the pixels (HiDPI),
# ONLY=regex limits the run to some screens, SCHEMES="dark" to one scheme.
set -euo pipefail

usage() { echo "usage: $0 OUTDIR   (inside the build image; binaries from \$CARGO_TARGET_DIR/debug)"; }
case "${1:-}" in -h | --help | "") usage; exit 2 ;; esac

out=$(realpath -m "$1")
mkdir -p "$out"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$here/target}/debug"
work="$(mktemp -d)"
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$work"' EXIT

# Icon lookup for the app id, as an installed package would provide it.
mkdir -p "$work/share/icons/hicolor/scalable/apps"
cp "$here/../../branding/switchyard-icon.svg" "$work/share/icons/hicolor/scalable/apps/com.rcsslabs.switchyard.svg"
export XDG_DATA_DIRS="$work/share:/usr/share"
export XDG_RUNTIME_DIR="$work/run"
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
export GDK_SCALE="${SCALE:-1}"
export GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
export HOME="$work/home"
mkdir -p "$HOME"

size="${SIZE:-1440x900}"
Xvfb :77 -screen 0 "${size}x24" -nolisten tcp &
export DISPLAY=:77
sleep 1

shot() { # name scheme screen [core flags...]
    local name=$1 scheme=$2 screen=$3
    # ONLY=regex limits a run to some screens while iterating.
    if [[ -n ${ONLY:-} && ! $name =~ $ONLY ]]; then return 0; fi
    shift 3
    # Every shot starts from the same remembered state, with the window as large as the screen.
    # With SCALE=2 the window is half the size in layout pixels, which is what fills the screen.
    mkdir -p "$HOME/.local/state/switchyard"
    # WINDOW=WIDTHxHEIGHT opens a smaller window on the same screen.
    local window=${WINDOW:-$size}
    # GROUPING=project|computer: how the sidebar groups the agents.
    # PLAN_AGENT=all|none|ID: whose plan the Plan screen opens on; else it takes its own pick.
    local plan=${PLAN_AGENT:+,\"plan_agent\":\"$PLAN_AGENT\"}
    printf '{"window_width":%d,"window_height":%d,"agent_grouping":"%s"%s}' "$(( ${window%x*} / ${SCALE:-1} ))" "$(( ${window#*x} / ${SCALE:-1} ))" "${GROUPING:-state}" "$plan" \
        >"$HOME/.local/state/switchyard/gnome-view.json"
    export SWITCHYARD_SOCKET="$work/core-$name-$scheme.sock"
    local core_pid=""
    if [[ ${NO_CORE:-} != 1 ]]; then
        "$target/switchyard-fake-core" "$SWITCHYARD_SOCKET" "$@" 2>/dev/null &
        core_pid=$!
        sleep 0.5
    fi
    ADW_DEBUG_COLOR_SCHEME="prefer-$scheme" dbus-run-session -- "$target/switchyard" --screen "$screen" >"$work/app.log" 2>&1 &
    local app_pid=$!
    sleep "${WAIT:-5}"
    import -window root "$out/$name-$scheme.png"
    kill "$app_pid" 2>/dev/null || true
    if [[ -n $core_pid ]]; then kill "$core_pid" 2>/dev/null || true; fi
    wait "$app_pid" 2>/dev/null || true
    if [[ -n $core_pid ]]; then wait "$core_pid" 2>/dev/null || true; fi
}

for scheme in ${SCHEMES:-light dark}; do
    shot agent-terminal "$scheme" "agent:ag-docdb"
    shot agent-plan "$scheme" "agent:ag-flaky:plan"
    shot agent-brief "$scheme" "agent:ag-docdb:brief"
    shot agent-diff "$scheme" "agent:ag-docdb:diff"
    shot agent-rules "$scheme" "agent:ag-docdb:rules"
    shot agent-info "$scheme" "agent:ag-docdb:info" --unpriced gpt-9-codex
    shot agent-info-bottom "$scheme" "agent:ag-docdb:info:bottom"
    # The workers diagram: 1, 5, 40 and 1000 workers, a box's details, filled, and the two sentences.
    shot agent-workers-alone "$scheme" "agent:ag-scratch:workers"
    shot agent-workers "$scheme" "agent:ag-docdb:workers"
    shot agent-workers-details "$scheme" "agent:ag-docdb:workers:a1"
    shot agent-workers-many "$scheme" "agent:ag-certs:workers"
    shot agent-workers-many-fit "$scheme" "agent:ag-certs:workers:fit"
    shot agent-workers-many-details "$scheme" "agent:ag-certs:workers:w3"
    shot agent-workers-filled "$scheme" "agent:ag-certs:workers:filled"
    shot agent-workers-thousand "$scheme" "agent:ag-flaky:workers"
    shot agent-workers-unsupported "$scheme" "agent:ag-done:workers"
    shot agent-workers-old-core "$scheme" "agent:ag-docdb:workers" --no-workers
    # One agent for each thing the orange dropdown can show.
    for case in command edit choice choices plan message finished long many failed elsewhere; do
        screen="agent:q-$case::ask"
        WAIT=7 shot "question-$case" "$scheme" "$screen" --questions
    done
    # What could not be delivered says so where the click was.
    WAIT=7 shot question-undelivered "$scheme" "agent:q-failed::answer" --questions
    shot question-bar "$scheme" "agent:q-command" --questions
    shot question-old-core "$scheme" "agent:q-command" --questions --no-answers
    # A finished turn: teal, not orange. In the sample one agent is finished and one asks.
    shot finished-bar "$scheme" "agent:q-finished" --questions
    shot finished-sidebar "$scheme" "agent:ag-flaky"
    shot finished-diagram "$scheme" "agent:q-finished:workers" --questions
    shot agent-failed "$scheme" "agent:ag-failed"
    shot agent-failed-program "$scheme" "agent:ag-failed" --no-claude --program-failure
    shot agent-scratch "$scheme" "agent:ag-scratch"
    # An older Core cannot run agents: the page says to update it.
    shot old-core "$scheme" "agent:ag-scratch" --old-core
    # The direct terminal: an agent waiting for its terminal, one open in another window, one cut off, the quit question.
    shot direct-waiting "$scheme" "agent:ag-scratch" --direct
    WAIT=14 shot direct-waiting-long "$scheme" "agent:ag-scratch" --direct
    shot direct-elsewhere "$scheme" "agent:ag-docdb" --direct
    shot direct-interrupted "$scheme" "agent:ag-flaky" --direct
    shot direct-quit "$scheme" quit --direct
    # An item of each source, at its top and further down.
    shot inbox-jira "$scheme" "inbox:item-do-4710"
    shot inbox-jira-table "$scheme" "inbox:item-do-4710:760"
    shot inbox-jira-comments "$scheme" "inbox:item-do-4710:9000"
    shot inbox-pull-request "$scheme" "inbox:item-gh-240"
    # Changing an item, and picking several.
    shot pull-request-actions "$scheme" "inbox:item-gh-240"
    WAIT=7 shot ticket-comment "$scheme" "change:item-do-4710:comment"
    WAIT=7 shot ticket-status-menu "$scheme" "change:item-do-4710:status"
    WAIT=7 shot three-selected "$scheme" "pick:item-do-4710,item-gh-231,item-gh-240"
    WAIT=7 shot start-three "$scheme" "start:item-do-4710,item-gh-231,item-gh-240"
    WAIT=8 shot start-results "$scheme" "start:item-do-4710,item-gh-231,item-gh-240:go"
    WAIT=6 shot new-agent-templates "$scheme" new-agent
    WAIT=6 shot new-agent-blanks "$scheme" "new-agent:review-pull-request"
    shot inbox-issue "$scheme" "inbox:item-gh-231"
    shot inbox-slack "$scheme" "inbox:item-sl-1"
    shot inbox-slack-working "$scheme" "inbox:item-sl-2"
    shot inbox-slack-failed "$scheme" "inbox:item-sl-3"
    # A failed Yumdrake run.
    shot inbox-yumdrake "$scheme" "inbox:item-yd-4812"
    WINDOW=560x900 shot inbox-yumdrake-narrow "$scheme" "inbox:item-yd-4812"
    shot inbox-source-down "$scheme" "inbox:item-do-4710" --source-down
    WINDOW=560x900 shot inbox-narrow "$scheme" "inbox:item-do-4710"
    WINDOW=560x900 shot inbox-narrow-table "$scheme" "inbox:item-do-4710:900"
    shot extensions "$scheme" "extensions:plugin:github-tools"
    shot extensions-skill "$scheme" "extensions:skill:code-review:review"
    shot extensions-install "$scheme" install
    shot extensions-old-core "$scheme" extensions --no-extensions
    shot inbox "$scheme" inbox
    shot usage "$scheme" usage
    shot usage-deleted-agents "$scheme" usage --deleted-agents
    shot usage-empty "$scheme" usage --empty
    shot usage-old-core "$scheme" usage --no-insight
    shot machine "$scheme" machine
    shot machine-container "$scheme" "machine:container:a81d55e0c9f2"
    shot machine-docker-not-running "$scheme" machine --docker not-running
    shot machine-docker-no-access "$scheme" machine --docker no-access
    shot machine-docker-empty "$scheme" machine --docker empty
    shot machine-docker-absent "$scheme" machine --docker none
    # The newest poll fails after the first answer: the old figures stay under a banner (waits for the next poll).
    WAIT=65 shot usage-stale "$scheme" usage --fail-after-first usage.history
    WAIT=14 shot machine-stale "$scheme" machine --fail-after-first machine.status
    shot machine-empty "$scheme" machine --empty
    shot machine-old-core "$scheme" machine --no-insight
    shot files "$scheme" files
    shot files-old-core "$scheme" files --no-insight
    shot extensions-warnings "$scheme" extensions --warnings
    shot inbox-empty "$scheme" inbox --empty
    shot extensions-empty "$scheme" extensions --empty
    for page in general sources agents credentials hosts finish obsidian; do
        shot "settings-$page-empty" "$scheme" "settings:$page" --empty
    done
    shot inbox-error "$scheme" inbox --fail inbox.list
    shot send-to-agent "$scheme" "send:item-do-4710"
    shot new-agent "$scheme" new-agent
    shot new-agent-old-core "$scheme" new-agent --no-remote-control
    shot suggest-found "$scheme" "send:item-do-4710" --suggest found
    shot suggest-looking "$scheme" "send:item-do-4710" --suggest looking
    shot suggest-unsure "$scheme" "send:item-do-4710" --suggest unsure
    shot suggest-problem "$scheme" "send:item-do-4710" --suggest problem
    for page in general sources agents credentials hosts finish templates obsidian; do
        shot "settings-$page" "$scheme" "settings:$page"
    done
    shot settings-agents-claude-missing "$scheme" "settings:agents" --no-claude
    shot settings-agents-old-core "$scheme" "settings:agents" --no-programs
    # The block of what agents are told is low on the page: run with SIZE=1440x1600 to see it.
    shot settings-agents-told "$scheme" "settings:agents" --plan --taught
    WINDOW=560x1600 shot settings-agents-told-narrow "$scheme" "settings:agents" --plan --taught
    shot settings-agents-told-none "$scheme" "settings:agents" --plan --no-taught
    shot settings-sources-old-core "$scheme" "settings:sources" --no-connectors
    # The connector cards, their form and the Inbox rows, under the names of the Mac's pictures.
    shot sources-connected-notset-unreachable "$scheme" "settings:sources" --connectors mixed
    shot sources-refused-unchecked-incomplete "$scheme" "settings:sources" --connectors bad
    WINDOW=640x900 shot sources-narrow "$scheme" "settings:sources" --connectors bad
    # The Yumdrake card with its two logins, and its form.
    WAIT=7 shot sources-yumdrake "$scheme" "connector:yumdrake_agents" --connectors mixed
    WAIT=7 shot sources-yumdrake-refused "$scheme" "connector:yumdrake" --connectors bad
    WAIT=7 WINDOW=560x900 shot sources-yumdrake-narrow "$scheme" "connector:yumdrake_agents" --connectors mixed
    WAIT=8 shot form-yumdrake-empty "$scheme" "connect:yumdrake" --connectors form
    yumdrake="yum.acme.example,,made-up-token,made-up-token"
    WAIT=8 shot form-yumdrake-refused "$scheme" "connect:yumdrake:$yumdrake:submit" --connectors form
    WAIT=8 WINDOW=560x900 shot form-yumdrake-narrow "$scheme" "connect:yumdrake:yum.acme.example" --connectors form
    shot sources-wrong-query "$scheme" "settings:sources" --connectors problems
    WAIT=7 shot sources-opened-from-inbox-slack "$scheme" "connector:slack" --connectors problems
    shot inbox-problem-rows "$scheme" inbox --connectors problems
    shot inbox-empty-with-problem "$scheme" inbox --connectors replace --empty-inbox
    # The smallest window.
    WINDOW=360x400 shot inbox-problem-rows-smallest "$scheme" inbox --connectors problems
    WINDOW=360x400 shot credentials-1password-smallest "$scheme" "settings:credentials" --connectors connected
    WINDOW=360x400 shot form-jira-smallest "$scheme" "connect:jira" --connectors form
    shot credentials-1password-connected "$scheme" "settings:credentials" --connectors connected
    shot credentials-1password-notset "$scheme" "settings:credentials" --connectors no-onepassword
    WAIT=7 shot credential-new "$scheme" "credential:new"
    WAIT=7 shot credential-aws-role "$scheme" "credential:aws"
    WAIT=7 shot credential-value-hidden "$scheme" "credential:hidden"
    WAIT=7 shot credential-value-shown "$scheme" "credential:shown"
    jira="acme.atlassian.net/jira/your-work,sam@acme.example"
    WAIT=7 shot form-jira-empty "$scheme" "connect:jira" --connectors form
    WAIT=7 shot form-jira-filled "$scheme" "connect:jira:$jira,made-up-token-1234567890" --connectors form
    WAIT=7 shot form-jira-checking "$scheme" "connect:jira:$jira,made-up-token:submit" --connectors form --connect-delay 30000
    WAIT=8 shot form-jira-refused-token "$scheme" "connect:jira:$jira,bad-made-up-token:submit" --connectors form
    WAIT=8 shot form-jira-refused-site "$scheme" "connect:jira:nosuch.atlassian.net,sam@acme.example,made-up-token:submit" --connectors form
    WAIT=8 shot form-jira-unreachable "$scheme" "connect:jira:$jira,offline-made-up-token:submit" --connectors form
    WAIT=7 shot form-jira-edit "$scheme" "connect:jira" --connectors connected
    WAIT=7 shot form-github-empty "$scheme" "connect:github" --connectors mixed
    WAIT=7 shot form-github-replace "$scheme" "connect:github" --connectors replace
    WAIT=7 shot form-slack-empty "$scheme" "connect:slack" --connectors form
    WAIT=8 shot form-slack-bot-token "$scheme" "connect:slack:,,xoxb-bad-made-up:submit" --connectors form
    WAIT=7 shot form-1password-empty "$scheme" "connect:onepassword" --connectors no-onepassword
    WAIT=7 shot jql-count "$scheme" "jql:assignee = currentUser()" --connectors connected
    WAIT=7 shot jql-error "$scheme" "jql:assignee === me" --connectors connected
    shot sources-old-core "$scheme" "settings:sources" --no-connect

    # The pull request of an agent: a failed check with its log, and ready to merge.
    WAIT=7 shot pull-failed "$scheme" "agent:ag-docdb:pull:log" --pulls failing
    WAIT=7 shot pull-ready "$scheme" "agent:ag-docdb:pull" --pulls ready

    # OpenCode, the third kind: the start form that says what it cannot do, and its row in Settings.
    # The Programs group is low on the page: run with SIZE=1440x1600 to see it.
    WAIT=7 shot kinds-new-agent "$scheme" "new-agent:bottom" --kinds --default-agent opencode
    WAIT=7 WINDOW=360x400 shot kinds-new-agent-small "$scheme" "new-agent:bottom" --kinds --default-agent opencode
    WAIT=7 shot kinds-agents "$scheme" "settings:agents" --kinds
    WAIT=7 WINDOW=360x1600 shot kinds-agents-narrow "$scheme" "settings:agents" --kinds

    # The picture in screenshots/ is taken with SIZE=1000x1300.
    WAIT=7 shot settings-telemetry "$scheme" "settings:telemetry" --telemetry problem

    # Search old work: the results, and a conversation at its match.
    shot search-results "$scheme" "search:multipart" --search
    WAIT=8 shot search-conversation "$scheme" "search:multipart:read:claude:aa1" --search
    WAIT=8 shot search-hebrew "$scheme" "search:multipart:read:claude:cc3" --search
    WAIT=8 shot search-long "$scheme" "search:needle:read:claude:dd4" --search

    # Freeing the disk from old copies.
    WAIT=7 shot disk "$scheme" disk --copies
    WINDOW=360x900 WAIT=7 shot disk-narrow "$scheme" disk --copies
    WAIT=7 shot disk-all "$scheme" disk:all --copies
    WAIT=7 shot disk-confirmation "$scheme" disk:confirm --copies
    WAIT=7 shot disk-confirmation-one-taken-out "$scheme" disk:out --copies
    WAIT=7 shot disk-confirmation-one-copy "$scheme" disk:one --copies
    WAIT=7 shot disk-confirmation-list-changed "$scheme" disk:changed --copies
    WAIT=7 shot disk-removing "$scheme" disk:removing --copies
    WAIT=8 shot disk-result "$scheme" disk:result --copies
    WAIT=8 shot disk-outcome-not-known "$scheme" disk:unknown --copies
    WAIT=7 shot disk-build-output "$scheme" disk:build --copies
    shot disk-agent-removed "$scheme" "agent:ag-done" --copies
    WAIT=7 shot disk-jump "$scheme" "jump:free disk" --copies
    # An agent in circles, two agents on one file, and the limits of the plans.
    WAIT=7 shot circles-and-collision "$scheme" "agent:ag-docdb" --watch
    WAIT=8 shot circles-tell "$scheme" "agent:ag-docdb::tell" --watch
    WAIT=8 shot circles-tries "$scheme" "agent:ag-docdb::tries" --watch
    WAIT=8 shot collision-tell "$scheme" "agent:ag-docdb::second" --watch
    WAIT=7 shot collision-list "$scheme" collisions --watch
    WAIT=7 shot limit-stopped "$scheme" "agent:ag-flaky" --watch
    WAIT=7 shot limits-popover "$scheme" limits --watch
    WAIT=7 shot limits-usage "$scheme" usage --watch
    WAIT=7 shot limits-new-agent "$scheme" new-agent:bottom --watch
    WAIT=7 shot limits-settings "$scheme" "settings:general" --watch

    # AWS: the card in each state, the row of an expired login, an alarm and a cost.
    for state in connected off none expired; do
        WAIT=7 shot "aws-card-$state" "$scheme" "connector:aws" --aws "$state"
    done
    for item in alarm cost; do
        shot "aws-inbox-$item" "$scheme" "inbox:item-aws-$item" --aws expired
    done
    shot aws-inbox "$scheme" inbox --aws expired

    # One more AWS screen, named by the caller: a state of the fake Core on a screen of the app.
    if [[ -n ${EXTRA_NAME:-} ]]; then
        shot "$EXTRA_NAME" "$scheme" "$EXTRA_SCREEN" --aws "$EXTRA_STATE"
    fi

    # The calendar card and the row above the Inbox. Run with ONLY=calendar; a tall SIZE shows the
    # whole card.
    for state in none accounts failed long; do
        WAIT=7 shot "calendar-card-$state" "$scheme" calendar --calendar "$state"
    done
    WAIT=7 shot calendar-card-waiting "$scheme" calendar:add --calendar accounts --direct
    WAIT=7 shot calendar-card-disconnect "$scheme" calendar:disconnect --calendar accounts --direct
    for row in meeting meeting-none manual problem running next soon long; do
        shot "calendar-row-$row" "$scheme" inbox --calendar "$row"
    done

    shot update-available "$scheme" inbox --update
    shot update-downloading "$scheme" inbox --update-downloading
    shot update-failed "$scheme" inbox --update-failed
    shot update-blocked "$scheme" inbox --update-blocked
    shot update-notes "$scheme" update-notes --update
    shot settings-general-update "$scheme" "settings:general" --update
    # Questions: four open and one finished, with project colours.
    asking=q-command,q-choice,q-plan,q-edit,q-finished
    WAIT=7 shot questions "$scheme" questions --questions --projects --asking "$asking"
    WAIT=7 shot questions-finished "$scheme" questions:finished --questions --projects --asking "$asking"
    WAIT=7 shot jump-empty "$scheme" jump --questions --projects --asking "$asking"
    WAIT=7 shot jump-search "$scheme" "jump:dev" --questions --projects --asking "$asking"
    WAIT=7 shot jump-yes "$scheme" "jump:answer yes" --questions --projects --asking "$asking"
    GROUPING=project shot sidebar-project "$scheme" "agent:ag-docdb" --projects
    GROUPING=computer shot sidebar-computer "$scheme" "agent:ag-docdb" --projects
    NO_CORE=1 WAIT=3 shot disconnected "$scheme" inbox
    # Progress, the ticket check, what agents should know, pictures and files.
    printf 'one\ntwo\n' >"$work/notes.txt"
    printf 'x' >"$work/node-3.tar.gz"
    WAIT=7 shot later-progress "$scheme" "agent:ag-docdb:info" --later
    WAIT=7 GROUPING=project shot later-sidebar "$scheme" "agent:ag-certs" --later --projects
    WAIT=7 shot later-ready "$scheme" "inbox:item-do-4702" --later
    WAIT=7 shot later-teach "$scheme" "teach:/home/dev/IdeaProjects/infra" --later --projects
    WAIT=7 shot later-new-agent "$scheme" "new-agent::$work/notes.txt" --later
    WAIT=7 shot later-settings "$scheme" "settings:agents" --later
    # Instruments on agents. SIZE=1440x2000 shows the whole Machine screen with "Left running".
    WAIT=7 shot insight-branches "$scheme" branches --insight
    WINDOW=360x900 WAIT=7 shot insight-branches-narrow "$scheme" branches --insight
    WAIT=7 shot insight-files "$scheme" "agent:ag-docdb:files" --insight
    WAIT=7 shot insight-environment "$scheme" "agent:ag-docdb:environment" --insight
    WINDOW=360x900 WAIT=7 shot insight-environment-narrow "$scheme" "agent:ag-docdb:environment" --insight
    WAIT=7 shot insight-bundles "$scheme" "agent:ag-docdb:bundles" --insight
    WAIT=7 shot insight-running "$scheme" machine --insight
    WAIT=7 shot insight-new-agent "$scheme" "new-agent::$work/node-3.tar.gz" --insight --later
    WAIT=7 shot insight-settings "$scheme" "settings:general" --insight
    WINDOW=1100x600 WAIT=7 shot insight-low-window "$scheme" "agent:ag-docdb" --insight
    WAIT=8 shot insight-start-sheet "$scheme" "start:item-do-4710,item-gh-231,item-gh-240" --insight
    # The plan screen: every state and source, and a long run of three versions.
    PLAN_AGENT=all WAIT=7 shot plan "$scheme" plan --plan
    PLAN_AGENT=all WAIT=7 shot plan-versions "$scheme" plan --plan-versions
    PLAN_AGENT=all WAIT=7 WINDOW=360x900 shot plan-narrow "$scheme" plan --plan
    # One agent at a time, on a busy day.
    WAIT=7 shot plan-needs-you "$scheme" plan --plan-busy
    PLAN_AGENT=yum WAIT=7 shot plan-one-agent "$scheme" plan --plan-busy
    PLAN_AGENT=jenkins WAIT=7 shot plan-failed "$scheme" plan --plan-busy
    PLAN_AGENT=all WAIT=7 shot plan-all-agents "$scheme" plan --plan-busy
    PLAN_AGENT=yum WAIT=7 WINDOW=640x900 shot plan-one-agent-narrow "$scheme" plan --plan-busy
    WAIT=7 WINDOW=360x900 shot plan-needs-you-narrow "$scheme" plan --plan-busy
    # The timeline, the reader for big logs and the tunnels.
    WAIT=7 shot timeline "$scheme" timeline --tools
    WAIT=7 shot logs "$scheme" logs:/var/log/api.log --tools
    WAIT=8 shot logs-search "$scheme" logs:/var/log/api.log:error --tools
    WAIT=7 shot tunnels "$scheme" machine --tools --insight
    WAIT=8 WINDOW=360x900 shot logs-narrow "$scheme" logs:/var/log/api.log --tools
    WAIT=7 WINDOW=360x900 shot timeline-narrow "$scheme" timeline --tools
done
echo "screenshots in $out"
