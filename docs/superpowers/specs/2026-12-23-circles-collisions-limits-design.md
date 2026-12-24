# 0.1.13: agents in circles, two agents in one file, limits

Chosen by the owner on 2026-12-23 from the page "Switchyard: 31 ideas": numbers 25, 36 and 40. For Mac, GNOME and KDE.

**25 and 36 only tell the owner.** Nothing in them stops, slows, holds back or changes an agent, its terminal, its files or its git state; there is no setting that would. Text reaches an agent only when the owner wrote or approved it and clicked, with one exception that the owner sets: "Continue by itself when the limit resets" (40), which is off at first. Text from a command, an error, a path or a log is plain text everywhere.

Facts are marked **(documented)**, **(seen here)** for this computer on 2026-12-23 with Claude Code 2.1.357, Codex 0.163.0 and git 2.54 (field names only, never text of a conversation), **(source)** for the Codex repository at `rust-v0.163.0`, **(assumed)** for what must be tested first. Documentation: `code.claude.com/docs/en/<page>`, `learn.chatgpt.com/docs/<page>`, `git-scm.com/docs`.

A new method serves both 25 and 36: `sessions.tell {id, text}` -> `{type: Step[]}`, the steps (`paste`, `enter`) an app types into the terminal of an agent that is working, as for `sessions.answer`. -32005 while the agent asks something in its terminal or its program is not running; -32602 for empty text or more than 16 KB. Both tools queue a message typed while they work and take it after the running tool call, in the same turn (seen here, both). For both, a `UserPromptSubmit` hook reports it then.

## 25. Notice when an agent goes in circles

**Signs, without asking a model.** Core already receives every tool call of an agent through the reporting hooks (`PostToolUse`, and for Claude Code `PostToolUseFailure` with `error`; documented: hooks). Two signs are kept for each agent and each of its subagents (`agent_id`), counted within one turn: from the owner's last message to the end of the turn.

- **The same error again.** A failed call is reduced to a mark: the tool, the first line of the command with spaces made one, and the line of the error. The line of the error is the last line of the output that is not empty, with numbers, hexadecimal ids, times, durations and temporary paths replaced, cut at 200 characters. Only the last 4 KB of an output are looked at. The sign holds when the same mark came **4 times, the first and the last at least 10 minutes apart**.
- **No change for a long time.** The agent has worked for 30 minutes of one turn and made 30 tool calls or more, and nothing in its folder changed and no commit was made. "Changed" is a mark of the folder (below), taken at most once a minute, and only after a call that can write (a shell command, an edit, a patch).

The mark of the folder: `git rev-parse HEAD` and `git --no-optional-locks status --porcelain=v2 -z`, hashed together with size and time of the files it names. `--no-optional-locks` keeps git from writing the index (documented: git, `GIT_OPTIONAL_LOCKS`; tested here: the index file is the same before and after). A folder that is no git repository has no second sign, and the first is told without "nothing changed".

Codex has no hook for a failed call (source: 12 events, no `PostToolUseFailure`). Its `PostToolUse` does **not** carry the exit code: `tool_response` is the output text alone (seen here). So Codex agents get only the second sign. The exit code does stand in Codex's log (`item_completed` of a `CommandExecution`), but the Runner's reader of workers does not read that record, and no reader is built for it.

**Behaviour.**

- The agent's row and its page get a quiet yellow bar: "This agent seems to go in circles for 24 min", and below it the facts in a sentence made by the app from numbers: "The same command failed 6 times with the same error. Nothing in the code changed since the fourth try." or "It has worked for 40 minutes and 55 steps, and no file changed." Under it the line of the error, monospace.
- **Show the tries**: the list of the tries with time, command, the line of the error, and "files changed before this try" or not.
- **Tell it something**: a text field (empty; Switchyard writes nothing for the owner here) and Send, which is `sessions.tell`.
- **It is fine**: the bar goes and does not come back for this agent, whatever it does later. The agent's menu has "Watch for circles again".
- One notice (`agent_in_circles`) when a sign first holds in a turn. It ends by itself, bar included, when a file changes, a commit is made, the owner sends a message or the turn ends; a later one in the same turn makes no second notice.
- Setting `notice_circles` (default on): off shows the bar without a notice.
- False alarms are expected and said in the bar's help text: a test that is run often on purpose, a long build, reading and research without edits, work that happens outside the folder (another repository, a remote system).

**Contract.** Capability `circles`.

```
Session.circles?  {since, kind, tries, calls?, sample?, command?, changed_after_try?}
sessions.circles {id} -> {tries: [{at, command, error, changed_before?}]}       (the newest 20)
sessions.circles_quiet {id, quiet} -> Session
```

- `kind`: `same_error` or `no_change`. `changed_after_try` is the number of the last try before which the folder changed (null: not known). Texts at most 300 characters. `Session.circles_quiet` (omitted when false) is stored in the session's own file `<data>/sessions/<id>/quiet.json`.
- Core keeps for one agent the marks of the last 50 failed calls and the 20 tries, in memory: a restart of Core starts counting again. Nothing of this is written to the database.
- Without the capability an app shows nothing.

**Hosts.** Hooks arrive from a host as they do today. The mark of the folder is a new `Op::FolderMark` of the Runner; with an older Runner the first sign works without "nothing changed" and the second not at all.

**Failure.** A git command that fails or takes more than 5 seconds gives no mark for that minute; three in a row end the second sign for this agent until its next turn.

**Limits.** It sees repetition, not sense: an agent that fails in a new way each time is not noticed, and one that waits for a slow test is. Only calls that hooks report count; what a subagent of Codex does in "code mode" may be invisible (assumed, see 0.1.12).

## 36. Warn when two agents change the same file

**How it is found, with git only, and without touching any index or working tree.** For each agent that has a worktree and is not done (running, waiting, in review with an open pull request), on the computer where the worktree is:

1. Its start: `git merge-base HEAD <base branch>`.
2. What it changed: `git --no-optional-locks diff --no-ext-diff --no-textconv -U0 <start>` (committed and not committed, against the start) and the untracked files of `git --no-optional-locks status --porcelain=v2 -z --untracked-files=all`. No `add`, no `stash`, no `fetch`, no checkout, no write of an index; git only reads (documented: git, git-diff, git-status).
3. Two agents of one repository on one computer that both changed a path are a pair for that file.
4. Lines: the `-U0` hunks give for each agent the lines of the start it replaced. When both agents have the same start, the lines **collide** when the ranges overlap or touch (git cannot merge changes that touch), else they are **apart**. When the starts differ and the base branch itself changed the file between them, the lines are **not compared**; when it did not, the ranges are still valid and are compared. A file that is new in both, renamed or binary collides as a whole.

**When.** For a repository with two or more such agents: two minutes after the first tool call that can write since the last look, never more often than every two minutes, one repository at a time. Step 2 runs only for agents that had such a call since their last look; the others keep their result. Output over 8 MB or more than 2000 changed paths: the agent is left out and the panel says so.

**Behaviour.**

- A card "Two agents, one file" in the sidebar's notices and on both agents' pages: "src/client.rs is changed by two agents", then for each agent its name, "Lines 40 to 62" and its state ("Running", "Pull request open"). With `collide`: "They will collide when the second one is merged." With `apart`: "Different places of the file: git can merge them." With lines not compared: "The lines could not be compared."
- **Show both changes**: the two patches of that file side by side, as plain text.
- **Tell the second one**: the second is the agent that is not in review, or the one that started later. A text field opens, filled with a message the owner can change: the file, the lines of the other agent, its branch and, when there is one, its pull request. Nothing goes without Send (`sessions.tell`; an agent that ended is offered "Continue" first, as in 0.1.11).
- **It is fine** on a card hides this file for these two agents. The card's menu also has "Never for this file in this project".
- A notice (`agents_same_file`) once for a pair and file, and only for `collide`. Never for lock files and the like (`Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `go.sum`, `*.lock`, `*.snap`): they are listed, greyed.
- The card goes when one of the two no longer changes the file, is merged, done or removed.

**Contract.** Capability `collisions`.

```
collisions.list -> Collision[]
Collision {id, project, host, path, lines, sides: Side[], second, found_at, quiet, notes?}
Side      {session_id, name, state, branch, ranges?: [from, to][], whole?, pull_url?}
collisions.diff {id} -> {path, sides: [{session_id, patch, cut}]}       (256 KB a side)
collisions.quiet {id, scope} -> Collision[]      (scope: "pair", "file" or "undo")
```

- `lines`: `collide`, `apart`, `unknown`. Three agents on one file are one `Collision` with three sides and the worst of the pairs. `Session.collisions` (omitted when 0) counts the cards that are not quiet.
- Event `collisions_changed {}`; clients list again. What was made quiet is in `<data>/collisions.json`; the results are in memory.
- Without the capability an app shows nothing. -32001 for a card that is gone.

**Hosts.** The comparison runs on the computer that has the worktrees (`Op::ChangedLines`); a Runner without it leaves its agents out, said once in the panel. **Agents on two different computers are not compared**, also for the same repository: they share no objects, and nothing is fetched for this.

**Failure.** A git command that fails or passes its time limit leaves that agent out for this look, with a note; the cards it was part of stay, marked with the time of the last good look.

**Limits.** Lines that do not touch can still break each other (a function changed here, called there): that is not seen. Two agents in one folder without worktrees are already named by `Session.other_agents` and are not part of this. A change that is only in the owner's own checkout is not compared.

## 40. See your limits before you hit them

**Facts.**

- **Claude Code tells the percentage in one documented place only: the input of a status line command**, `rate_limits.five_hour` and `rate_limits.seven_day`, each `{used_percentage, resets_at}` (0 to 100; seconds since 1970). Only for a claude.ai Pro or Max login, only after the first answer of a session; each part may be missing (documented: statusline; from 2.1.80).
- Its log has no percentage. Seen here, not documented: when a limit is reached, a line carries `quotaLimits {status, rateLimitType, resetsAt, overageStatus, …}` (seen values: `rejected`, `five_hour`). The hook `StopFailure` has `error: rate_limit` without a time (documented: hooks; seen here: the limit of the plan arrives this way too). Claude Code then continues by itself at the reset: a `Notification` of type `quota_auto_resume_fired`, then a `UserPromptSubmit` of its own, which is not the owner writing (seen here).
- **Claude Code already continues by itself**: "Continuing automatically at 3:45pm", setting `autoContinueAtUsageLimit`, on by default in a terminal with a claude.ai login; not for a reset more than 24 hours away, at most three times in a row, and after a long sleep of the computer it needs Return; `Notification` of type `quota_auto_resume_fired`, `_stale`, `_disabled` (documented: interactive-mode, hooks; from 2.1.234).
- There is no documented address to ask Anthropic for the usage. `/usage` shows it in the terminal only.
- **Codex writes its limits into its log** with every `token_count` event: `rate_limits {primary, secondary, plan_type, credits, limit_id, rate_limit_reached_type, …}`, a window being `{used_percent, window_minutes, resets_at}` (source: `protocol/src/protocol.rs`; seen here with these names; versions before 0.50 wrote `resets_in_seconds`). Which window is the 5 hours is told by `window_minutes`, not by its place. Its app server has `account/rateLimits/read` (documented: app-server).
- A reached limit ends Codex's turn with `usage_limit_exceeded` and the time to try again; the session stays open. **Codex does not continue by itself** (nothing found in documentation or source). No hook of Codex carries limits.

**How Core learns them.**

- **Codex**: the Runner part that reads usage also keeps the newest `rate_limits` of the logs of the agents, and at the start of Core of the newest log on the computer (its last 64 KB).
- **Claude Code**: Switchyard's settings file for an agent (`--settings`, where its hooks are) gets a `statusLine` that runs `yard statusline`. It reads the input, hands `rate_limits` to Core, **then runs the status line command the owner has configured, with the same input, and prints what that prints**: the owner sees the same line as in any terminal. With no command of the owner it prints nothing. Tested (seen here): the settings file of the command line wins over the user, project and local files; the owner's command is, in this order, that of the local, the project and the user settings, run with `/bin/sh -c`; project settings are those of the folder the agent starts in, and in a worktree the local settings of the main checkout count too. **An empty answer prints no text but leaves one blank row above the footer** (without a `statusLine` there is none). Accepted: Switchyard sets its status line also for an owner without one, because the percentage is what this feature is for.
- **What is shown when the percentage is not told** (an API key, a Team plan, or no Claude agent since the last reset): "Claude Code does not tell how much is left", and what is known: "Limit reached, new at 18:00" from `StopFailure` and the log, or nothing. Never an estimate from tokens.

**Behaviour.**

- "Limits" in the sidebar's foot and as a card of the Usage screen: one row for each window that is known, "Claude Code, 5 hours", "Claude Code, week", "Codex, 5 hours", with the bar, the percentage, "as of 14:02" when the figure is older than 5 minutes, and one of: "at this speed full at 16:40, new at 18:00", "enough until Sunday" (the reset comes first), "enough", "limit reached, new at 18:00".
- **Speed**: Core keeps a figure for each window every 5 minutes, for a day. The speed is the rise over the last 30 minutes; it needs two figures 10 minutes apart and a rise of one point. "Full at" is said only when it comes before the reset; otherwise only the percentage and the reset.
- A notice `limit_near` when a window will be full within 30 minutes and before its reset, or passes 90 %; `limit_reached` when an agent stopped for it. Each once for a window and its reset. Setting `limit_notices` (default on).
- **Continue by itself when the limit resets** (`continue_after_limit`, off at first). Under it, always: "3 agents would go on at 18:00".
  - An agent that stopped for a limit is marked (`Session.limit_stop`), with the reset when it is known.
  - On, and one minute after the reset: for each marked agent whose program still runs, that still waits, and to which the owner wrote nothing since, the app that shows its terminal types "Continue where you stopped." and Return. One agent after the other, 20 seconds apart.
  - **Claude Code is left to its own continuing first**: Switchyard types only when the agent is still waiting 3 minutes after the reset, or when Claude Code said it will not (`quota_auto_resume_stale`, `_disabled`). The panel says "Claude Code continues by itself" while its own setting does it.
  - At most three times in a row for an agent without a message of the owner. No reset time known: nothing is typed, the row says so. An agent that ended is not started; an agent whose app is closed has no terminal.
  - A notice `limit_continued` names the agents that were continued.
- **Suggest the tool with more left for new agents** (`suggest_agent_by_limits`, off at first), with "now: Codex". On: the New agent form starts with that tool chosen and the line "Codex has more left". It needs both tools installed, logged in and known, and 10 points between their fullest windows; a template, a repository's setting or the owner's choice wins. Running agents never change.

**Contract.** Capability `limits`.

```
limits.get -> Limits
Limits      {tools: ToolLimits[], waiting: [{session_id, continues_at?}], suggested_agent?}
ToolLimits  {agent, host?, plan?, source, problem?, windows: LimitWindow[]}
LimitWindow {id, minutes, used_percent?, resets_at?, as_of, full_at?, outlook, reached}
Session.limit_stop? {agent, window?, resets_at?, continued}
terminal_type {session_id, client_id, steps: Step[], reason: "limit_reset"}     (event)
```

- `source`: `status_line`, `log`, `none`. `id`: `five_hours`, `week` or `other` (then `minutes` says it). `outlook`: `full_before_reset`, `enough`, `unknown`.
- `limits_changed` (`Limits`) at most every 30 seconds. `terminal_type` goes to the client that registered the agent's terminal; it types the steps as it does for an answer, and only if the session still shows `limit_stop` when it arrives. An app that does not know the event types nothing: such an agent stays as it is.
- The figures of a day are in `<data>/limits.json`; the settings are in `Settings`. Without the capability an app shows no limits.
- `yard statusline` always ends with 0 and prints only what the owner's command printed, also when Core is not there.

**Hosts.** Limits belong to the login, not to the computer. A host reports through its Runner (`Op::Limits` for Codex; `yard statusline` for Claude Code). Figures with the same reset time are one row, the newest wins; a host whose reset differs (another login) gets rows of its own with `host`. A Runner without the operation: that host's Codex is not known; said in the panel.

**Failure.** A figure whose `resets_at` has passed is dropped and the window shows "new since 18:00" until the tool tells again. A log that cannot be read changes nothing. A status line of the owner that fails or takes longer than 2 seconds prints nothing for that round and is reported once in the panel, with its exit code.

**Limits of this feature, against the mockup.**

- The figure for Claude Code exists only after a Claude agent ran in Switchyard since the last reset, and it is as old as that agent's last answer. With all agents idle the row ages and says so.
- "Agents go on by themselves" needs the app open and the agent's program alive. What goes on is a new message, not the interrupted step.
- Limits of single models (an "Opus week") and bought extra usage are not told by the status line and are not shown. For Codex, `credits` is shown as "credits left: yes or no", no amount.
- Both formats can change with a release of the tools; an unknown shape shows "not told", never a wrong figure.

**Review focus:** a test that fails 40 times a minute; an error line with a secret in it (shown, never logged, never sent anywhere); "It is fine" clicked in one app while another shows the bar; 50 agents in one repository; a worktree in the middle of a rebase; a file renamed by one agent and edited by the other; a path with spaces, newlines or Hebrew; an index that must stay byte for byte the same after a look (test it); the owner's status line command that prints colours, takes 5 seconds or reads its own settings; two apps open when `terminal_type` arrives; the computer asleep over the reset; a reset time in the past; Claude Code's own continuing and Switchyard's meeting in one terminal.

## Open for the owner

- Nothing needs an answer before work starts. Decided here, to be overruled if wanted: the percentage of Claude Code is read through a status line that passes the owner's own line on unchanged (TypeSafe, choice among this, the log alone without a percentage, and a paid request every few minutes: 1.00 for this); both switches of 40 are off at first.
- The test of the status line passed but for one point: an owner without a status line of their own sees one blank row in Switchyard's Claude Code agents.

## Tasks

**Core first:**

1. `crates/proto/src/model.rs`, `rpc.rs`, `docs/api.md`: `sessions.tell`, the types above, capabilities `circles`, `collisions`, `limits`, the notices, the settings. Accepted when old fixtures still parse.
2. **A test of the facts, before the rest of 40** (`scripts/check-limits.sh`, run by hand, result written into `docs/api.md`): the three points about `statusLine`; `StopFailure` at a plan limit; the exit code in Codex's `PostToolUse`; a message typed while each tool works.
3. Tell: `crates/core/src/engine/questions.rs`. Tests `crates/core/tests/questions.rs`: `tell_gives_paste_and_enter_for_a_working_agent`, `tell_is_refused_while_a_dialog_is_open`.
4. Circles: `crates/core/src/engine/circles.rs`, `hooks.rs`, `crates/workspace/src/git.rs` (`folder_mark`), `crates/runner/src/ops.rs`. Tests `crates/core/tests/circles.rs`: `the_same_error_four_times_in_ten_minutes_is_said_once`, `numbers_and_paths_in_an_error_do_not_make_it_new`, `a_change_of_a_file_ends_it`, `quiet_stays_quiet_after_a_restart`, `no_change_needs_thirty_minutes_and_thirty_calls`, `nothing_is_ever_sent_or_stopped`; `crates/workspace`: `a_mark_leaves_the_index_byte_for_byte`.
5. Collisions: `crates/core/src/engine/collisions.rs`, `crates/workspace/src/git.rs` (`changed_lines`), `ops.rs`. Tests `crates/core/tests/collisions.rs`: `touching_ranges_collide_and_distant_ones_are_apart`, `different_starts_are_compared_only_when_the_base_left_the_file_alone`, `a_new_file_in_both_collides_whole`, `lock_files_make_no_notice`, `quiet_for_a_pair_and_for_a_file`, `agents_on_two_computers_are_not_compared`; `crates/workspace`: `changed_lines_leaves_index_and_worktree_alone`.
6. Limits: `crates/core/src/engine/limits.rs`, `crates/usage/src/lib.rs` (`codex_rate_limits`), `crates/yard/src/commands.rs` (`statusline`), `crates/workspace/src/launch.rs`. Tests `crates/core/tests/limits.rs`: `codex_windows_are_named_by_their_minutes`, `an_old_log_with_resets_in_seconds_is_read`, `full_at_is_said_only_before_the_reset`, `a_passed_reset_drops_the_figure`, `continue_is_off_at_first_and_types_nothing`, `continue_waits_for_claudes_own`, `continue_stops_after_three`, `an_owners_message_ends_the_mark`; `crates/yard`: `statusline_prints_what_the_owners_command_prints`, `statusline_without_core_still_prints`.

**Then each app**, the three at the same time, each feature hidden without its capability:

- **Mac**: `Sources/SwitchyardKit/Circles.swift`, `Collisions.swift`, `Limits.swift`, `CoreAPI.swift`, `AppStore.swift` (`terminal_type`); views `CirclesBar.swift`, `CollisionViews.swift`, `LimitsView.swift`, `AgentView.swift`, `UsageView.swift`, `SettingsView.swift`. Tests `CirclesTests`, `CollisionsTests`, `LimitsTests`, `TerminalTypeTests`.
- **GNOME**: `core/src/circles.rs`, `collisions.rs`, `limits.rs`, `controller.rs`; `app/src/agent.rs`, `sidebar.rs`, `usage.rs`, `settings.rs`, `runterm.rs`. Tests `core/tests/circles.rs`, `collisions.rs`, `limits.rs`.
- **KDE**: `src/models/circles.*`, `collisions.*`, `limits.*`, `app/terminalbridge.cpp`; `qml/CirclesBar.qml`, `CollisionCard.qml`, `LimitsCard.qml`, `UsagePage.qml`, `SettingsPage.qml`. Tests `tst_circles.cpp`, `tst_collisions.cpp`, `tst_limits.cpp`.

Accepted for each app when: no button of 25 or 36 does anything to an agent but Send; "It is fine" holds after a restart of the app; the text for the second agent can be changed and is sent once; a window without a figure says so and shows no bar; `terminal_type` is typed once with two apps open; both switches are off in a new installation; the screens are shot in light and dark.
