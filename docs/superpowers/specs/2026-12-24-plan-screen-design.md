# 0.1.15: the plan screen

Chosen by the owner on 2026-12-24 from the page "Switchyard: tools for engineers": number 61, the owner's own idea. For Mac, GNOME and KDE.

**Why.** The owner asks an agent "status report" many times a day, and each answer is a long text that is old a minute later. The real use is one agent that runs for days with many subagents and works through several versions; each version has features, reviews, tests, a pull request, a merge, a tag and a release. **The screen must be useful without the owner setting anything up**: what Switchyard already knows comes in by itself, and what only the agent knows the agent states with one command.

**Not a goal.** A percentage of the work, a time left, a date. Nobody measures them, so the screen never shows one. Nothing here decides, holds back or checks anything an agent does: the screen shows, and a click of the owner does what its button says.

Facts are marked **(documented)** (`code.claude.com/docs/en/<page>`, `learn.chatgpt.com/docs/<page>`, `docs.github.com`), **(seen here)** for the code of Switchyard 0.1.14 and for Claude Code 2.1.357 and Codex 0.163.0 on this computer (only `--help` and field names; no text of a conversation was read), **(assumed)** for what must be tested first.

## Facts

- Core already has an agent's own step list and its last action, kept in a file of the session (seen here: `crates/core/src/engine/progress.rs`, `docs/api.md` "Progress"). The list is flat: steps, no goals, and nothing about what comes after the agent's own work. With the setting `step_lists` on, agents that Switchyard starts keep such a list.
- Core reads who works inside an agent: subagents with title, state, start and end (seen here: `crates/runner/src/workers.rs`, `sessions.workers`). A subagent of Claude Code reports its own step list with its `agent_id` (documented: hooks).
- Core follows the pull request of an agent: state, checks, review, merge state, the merged commit (seen here: `crates/core/src/engine/pulls.rs`, `crates/intake/src/pulls.rs`). It knows nothing yet about tags and releases. GitHub lists both (documented: `GET /repos/{owner}/{repo}/tags`, `/releases`); it has no call for "which tag holds this commit", so that is asked of git in the repository: `git tag --contains <commit>`, which only reads.
- The state changes of every agent are already recorded with their time (seen here: table `session_states`, `crates/store/src/history.rs`).
- `yard` is in an agent's reach: its hooks call it by its full path, and `SWITCHYARD_SOCKET` and `SWITCHYARD_SESSION_ID` are in its environment, on a host too (seen here: `docs/api.md` "Environment and tools").
- Claude Code takes `--append-system-prompt <text>` (seen in `--help`; documented: cli-reference). Codex has no such option in `--help`. Assumed: its configuration key `developer_instructions` can be given with `-c`; to be tested with 0.163.0 as `tools.update_plan` was (`Op::CodexNamesPlanTool` is the pattern).
- Assumed: an agent follows two sentences that ask it to state its plan with a command. Some will not, or will stop after a while. The design counts on that.

## Where a step comes from

Every step carries its source, and the screen shows it as a small word, so that a fact is never mistaken for a claim.

| Source | What | From |
|---|---|---|
| `stated` | goals and steps the agent stated, also those still to come | `yard plan`, below |
| `list` | the agent's own step list, and those of its subagents | `progress.rs` |
| `worker` | a subagent or background command that runs or ended | `workers.rs` |
| `session` | the agent itself: works, waits for the owner, failed, ended | the session's state |
| `pull` | pull request opened, in review, merge state, merged | `pulls.rs` |
| `check` | checks of the pull request: running, passed, which failed | `pulls.rs` |
| `tag`, `release` | a tag that holds the merged commit; a GitHub release of that tag | new: `git tag --contains`, GitHub releases |
| `owner` | a goal, a step or a state the owner set by hand | `plan.edit` |

**What is observed wins over what is said.** A stated step that names a pull request, a tag or a subagent takes its state from there; the agent's word stays visible beside it when the two differ ("the agent said done; 2 checks fail").

## How an agent states a plan

One command, because a command can answer: it says what was wrong, so the agent can correct it, and it works the same on a host. (A file in the agent's folder would need watching on every host and could not answer. The step list of the tools cannot hold goals or steps of later work.)

```
yard plan set          # the whole plan of this agent as JSON on stdin; replaces its earlier one
yard plan step ID STATE [--note TEXT] [--waiting-for TEXT]
yard plan show         # what Switchyard holds for this agent, as JSON
```

```json
{"groups":[{"id":"4.14","title":"Version 4.14","goals":[
  {"id":"upload","title":"Upload large files in parts","steps":[
    {"id":"tests","title":"Tests for files over 2 GB","state":"running","by":"test writer"},
    {"id":"pr","title":"Pull request","state":"todo","pull":415},
    {"id":"tag","title":"Release tag","state":"todo","tag":"v4.14.0"}]}]}]}
```

- `state`: `todo`, `running`, `waiting`, `done`, `failed`, `skipped`. `waiting_for` says for what ("you", "review", "the other pull request"). `by` names the subagent that does it; Core matches it to a worker by title when it can. `pull` (number or address), `tag` and `release` tie a step to what Core observes.
- Two levels above the steps: groups (versions) and goals (features). A plan without groups is one group named after the agent.
- Limits: 256 KB, 20 groups, 200 goals, 2000 steps, 200 characters a title, 500 a note. Over a limit, an unknown state, or JSON that does not parse: nothing is taken, `yard` prints the reason with the place and ends with 2. This command is not a hook; it may fail aloud.
- The plan belongs to the session that states it. Ids are the agent's own and must stay the same between calls: a step that keeps its id keeps its history.
- A subagent may call it too; its plan is its parent's (the session is the same).

**How an agent learns the command.** Setting `plan_reports`, "Let agents state their plan" (on unless switched off, as `step_lists` is). On: an agent that Switchyard starts or continues gets a short text, about 100 words, that names the command with the full path of `yard`, the shape above and when to call it (when the plan is made, when a step changes). Nothing is written into `~/.claude`, `~/.codex` or the repository.

- Claude Code: `--append-system-prompt`. An agent that is continued gets it too, so the agent that already runs for days states its plan from the next start on.
- Codex: `-c developer_instructions=…` when the test shows that the installed version takes it; otherwise the text ends the first message of a new agent, and a continued one gets nothing.
- Settings shows the exact text, with the switch.
- **Ask for its plan**: a button on any agent's row of the screen. It types the same text as a message to that agent, on the click, as `sessions.tell` does. This is the way for an agent that was started before, for Codex without the option, and for an agent that forgot.

**When the agent states nothing**, the screen is still filled, from what is observed:

- Each agent is one goal, named as the agent. Its steps are its own step list. Without a list there is one step, "The agent's work", with the agent's state and its last action as the note.
- Each subagent of the present run is a step under it ("Subagent: update the callers", running for 12 min). Ended ones fold into "14 subagents finished, 1 failed".
- Then, only as far as they exist: "Pull request #415", "Checks", "Merged", "Tag v4.14.0", "Release". A step still to come is shown only when it is certain to come: an open pull request has "Merge" to come. Tags and releases to come are shown only when stated.
- Goals are grouped by project. So the owner sees every agent and what happens to its work after it, and the only thing missing is the future that nobody has said.

## Behaviour

- **Plan** is in the sidebar, above the agents, and in Cmd-K. Its mark shows how many things wait for the owner.
- On top: "Everything that is ordered", with the counts of done, running, waiting, failed and to come. They are counts of steps, nothing else.
- Under it, one line: "Since you looked 2 hours ago: 5 steps were finished, 1 failed, 2 now wait for you." A click lists those changes, newest first, each a link to its step. The moment of "looked" moves when the owner leaves the screen or presses "Mark as seen"; it is one moment for all apps of the owner.
- **Waits for you**, at the right: open questions of agents (the words of the question bar, with "Answer", which opens the dropdown of that agent), steps stated as waiting for the owner, and pull requests that are ready to merge.
- The groups, each with its goals, each goal with "3 of 7" and its steps:
  - done: a tick, and when;
  - running: by which agent or subagent, and since when;
  - waiting: for what, and since when;
  - failed: the reason in a line (the failed check's name, the agent's failure, the stated note), with "Open";
  - to come: plain;
  - skipped: struck through.
- A stated step whose agent no longer works on it is not shown as running: "said running at 09:10; the agent waits for you" or "…; the agent ended". Nothing is assumed about it.
- A click on a step opens what it stands for: the agent's terminal, the subagent in the workers panel, the pull request panel, the release on GitHub.
- A goal that is all done folds to one line after a day. "Show finished" brings them back.
- **The owner's additions**, all optional: a new group or goal; drag an agent's goal into a group or onto a goal ("this agent works for that goal"); rename; reorder; hide; set a step's state by hand (it then shows `owner` as its source and "set by you"). An owner's goal with agents assigned counts their steps.
- An agent that is removed from the list leaves its finished steps in the goals the owner made; its own derived goal goes with it.
- Texts of plans come from an agent: plain text, never markup, cut with "…".

## Contract

Capability `plan`.

```
plan.get {} -> Plan
plan.seen {} -> Plan                       ("Mark as seen", and when the screen is left)
plan.report {session_id, plan}  -> {steps}  (what `yard plan set` calls; -32602 with data {path, reason})
plan.step {session_id, id, state, note?, waiting_for?} -> {}
plan.ask {session_id} -> {type: Step[]}     (the message that asks an agent for its plan)
plan.edit {op, ...} -> Plan                 (the owner's additions)

Plan      {groups: PlanGroup[], counts, seen_at?, changes: PlanChange[], waits: PlanWait[], notes?}
PlanGroup {id, title, source, goals: PlanGoal[]}
PlanGoal  {id, title, source, session_ids: string[], done, total, steps: PlanStep[], hidden?, folded?}
PlanStep  {id, title, state, source, session_id?, worker?, by?, since?, waiting_for?, note?,
           said?: {state, at}, stale?, link?: {kind, text, url?}}
PlanChange {at, group, goal, step, title, from?, to}
PlanWait  {kind, session_id, title, text?, since, question_id?, url?}
```

- `counts` is `{done, running, waiting, failed, todo, skipped}`. `source` of a group or goal: `stated`, `project`, `owner`. `said` is the agent's word when what is observed differs. `stale` (left out when false): stated as running or waiting, and its agent does not work.
- `changes` holds what changed since `seen_at`, at most 200, newest first. Core keeps the last 2000 changes of 30 days in `<data>/plan-log.jsonl`.
- `PlanWait.kind`: `question`, `step`, `pull`.
- `plan.edit` ops: `add_group`, `add_goal`, `rename`, `move`, `assign {session_id, goal}`, `unassign`, `hide`, `show`, `set_step {state or null}`, `delete` (only what the owner made).
- `plan_changed {}` follows a change, at most once in 2 seconds; a client then calls `plan.get`. While the screen is visible a client also calls it every 10 seconds: that is what keeps Core reading the subagents of all agents; otherwise it reads them only for an agent whose panel is open, as today.
- Stored in `<data>/plan.json`: the stated plans by session, the owner's additions, `seen_at`. Written with `own_file.rs`. No table in the database; an older version ignores the files.
- Errors: -32001 an unknown session, goal or step; -32602 a plan that does not fit; -32005 an edit of what the owner did not make.
- Without the capability an app shows no Plan entry. `yard plan` of a newer `yard` against an older Core prints "This Switchyard does not keep plans" and ends with 0, so an agent that was told about it is not disturbed.

## Failure

- `plan.json` that cannot be read is kept as `plan.json.broken` and a new one is begun; the screen says so once. Observed steps are not affected.
- GitHub does not answer: steps from pull requests keep their last state with "as of 14:02", as the panel does.
- Tags cannot be read (no repository on this computer, a git error): no tag step, and a note in `notes`.
- An agent states a plan and then never updates it: its running steps become `stale` when the agent stops working, and observed steps go on. "Ask for its plan" is on the row.

## Hosts

`yard plan` on a host talks to the Runner's `agent.sock`, which passes it to Core as it passes hook events; a host that is not connected answers the agent "not connected, try again". Step lists, subagents and tags of a host are read by its Runner (`Op::Workers`, new `Op::TagsWith {repo, commit}`). An older Runner does not know `plan`: its agents get no text about the command (Core asks the Runner's version first), and their goals are the derived ones.

## Limits

- What an agent states is its claim. Only steps tied to a pull request, a check, a tag, a release or a subagent are facts.
- A plan is as fresh as the agent's last call. The screen shows when that was for each goal.
- Subagents of Codex that work in "code mode", and background or cloud sessions of Claude Code, may not be seen (as in 0.1.12).
- The text for the agent costs it about 150 tokens for each start.
- Differs from "See how far each agent is" (0.1.12): that is the list of one agent in its row. This is all agents together, with goals above the steps, the steps that come after the agent's own work, and what changed since the owner looked.

**Rules added after the review of Core** (one agent that goes through several versions):

- What was observed is kept by pull request (address, merge commit) and by repository (tags, releases), so it stays done. A named tag or release that exists is done; a merged pull request named in the same group and not held by it, or an open one while none of the group is merged, keeps it to come, with a note. A step stated again under another id, with the same title, goal and state, is no news.
- Steps Core sees carry the pull request number or the tag in their id; earlier pull requests fold into one line each; a stated plan keeps what no step speaks of as "Seen by Switchyard".
- A plan without steps takes the plan back. A waiting step is stale only when its agent has ended.
- Tags and releases are read once for a repository, not again once found, and not for work finished more than 7 days ago. A stated pull request that is not the present one is read once, and again only while it is open.
- The limit is 1 MB and a refusal names the place; a failed write is tried again; a broken `plan.json` is said once and never overwritten.

**Review focus:** a plan of 2000 steps; the same id twice; a plan stated by a subagent while its parent states another; `yard plan set` twice at once; a title with markup, a newline or Hebrew; a step tied to a pull request of another repository; a pull request merged by squash, then tagged; a tag made before the merge; 50 agents with 20 subagents each while the screen is open; "seen" pressed in one app while another shows the screen; an agent removed while it is assigned to an owner's goal; the taught text with a path of `yard` that holds a space; an older Core with a newer `yard`.

## Open for the owner

- **Should "Let agents state their plan" be on at first?** Decided here: on, as you chose for step lists, because without it a new agent never states what is still to come. It adds a short text to what the agent is told at its start; Settings shows the text. Off: the screen still works from what is observed, and "Ask for its plan" asks one agent on a click.
- Nothing else changes what gets built.

## Tasks

**The contract first, on day one** (`crates/proto/src/plan.rs`, `rpc.rs`, `docs/api.md` "Plan", capability `plan`, a fixture `crates/core/tests/fixtures/plan.json` with every state and source). With it the three apps start at once against their fake Core; nothing else of Core is needed for them to begin.

**Core:**

1. Stated plans: `crates/core/src/engine/plan.rs` (new), `crates/yard/src/commands.rs` (`plan set`, `step`, `show`), `crates/runner/src/server.rs` (pass on). Tests `crates/core/tests/plan.rs`: `a_stated_plan_replaces_the_earlier_one_of_that_agent`, `a_plan_over_its_limits_is_refused_with_the_place`, `a_step_keeps_its_history_by_its_id`, `texts_are_plain_and_cut`; `crates/yard`: `plan_set_prints_the_reason_and_ends_with_two`, `an_older_core_is_said_and_ends_with_zero`.
2. Derived plans: `plan.rs` reading `progress.rs`, `runs.rs` (workers), `pulls.rs`. Tests: `an_agent_without_a_plan_is_one_goal_with_its_step_list`, `an_agent_without_a_list_is_one_step`, `subagents_of_the_present_run_are_steps_and_ended_ones_fold`, `a_pull_request_adds_checks_and_merge`, `nothing_to_come_is_invented`.
3. Observed over said: tests `a_step_tied_to_a_pull_request_takes_its_state_from_github`, `the_agents_word_stays_when_it_differs`, `a_running_step_of_an_agent_that_waits_is_stale`.
4. Tags and releases: `crates/workspace/src/git.rs` (`tags_with`), `crates/intake/src/github.rs` (`releases`), `crates/runner/src/ops.rs`. Tests: `a_tag_that_holds_the_merge_is_a_step`, `a_release_of_that_tag_is_a_step`, `reading_tags_changes_nothing`.
5. Changes and seen: tests `changes_since_seen_are_listed_newest_first`, `seen_is_one_moment_for_all_clients`, `the_log_keeps_thirty_days`.
6. Owner's additions: tests `an_agent_assigned_to_a_goal_counts_there`, `only_the_owners_own_goals_can_be_deleted`, `a_removed_agent_leaves_its_finished_steps_in_an_owners_goal`.
7. Teaching: `crates/workspace/src/launch.rs`, `crates/core/src/engine/runs.rs`, `crates/runner/src/codex_config.rs`, `tell.rs` (`plan.ask`). Tests `crates/core/tests/launch.rs`: `claude_gets_the_text_at_start_and_when_continued`, `codex_gets_it_only_when_its_version_takes_it`, `off_adds_nothing`, `nothing_is_written_into_the_tools_homes`; a test by hand with both tools in a temporary home, written into `docs/api.md`: does an agent call the command.

**Each app, at the same time** (hidden without the capability):

- **Mac**: `Sources/SwitchyardKit/Plan.swift`, `PlanModels.swift`, `CoreAPI.swift`; `Sources/Switchyard/PlanView.swift`, `RootView.swift`, `JumpPalette.swift`, `SettingsView.swift`; `FakeCoreKit` scenario from the fixture. Tests `PlanTests`: `countsAreCountsOfSteps`, `aStaleStepIsNotShownAsRunning`, `changesSinceSeenAreListed`, `aStepOpensWhatItStandsFor`.
- **GNOME**: `core/src/plan.rs`, `api_types.rs`; `app/src/plan.rs`, `sidebar.rs`, `settings.rs`. Tests `core/tests/plan.rs`.
- **KDE**: `src/models/plan.*`, `client/wire.cpp`; `qml/PlanPage.qml`, `PlanGoal.qml`, `Sidebar.qml`, `SettingsPage.qml`. Tests `tst_plan.cpp`.

Accepted for each app when: the screen shows the fixture with every state and source; no figure but counts of steps appears anywhere; a running step names who and since when, a waiting one for what; a stale step reads "said running at…"; "Answer" opens that agent's question; leaving the screen moves "seen" and another open app follows; an agent's text with `<b>`, `**` and a link is shown as typed; the owner can add a goal, drag an agent onto it and undo both; light and dark are shot.
