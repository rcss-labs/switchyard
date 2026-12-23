# Workers diagram Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkboxes.

**Goal:** a live diagram of an agent's subagents and background commands. **Spec:** `docs/superpowers/specs/2026-12-23-workers-diagram-design.md`
**Architecture:** the Runner reads the CLIs' logs and returns `Worker`s; Core offers two calls; each app lays out and draws.

## Global Constraints
- The names and limits in the spec's Contract, exactly. Unknown or broken log lines are skipped, never an error for the whole answer.
- Tests use made-up logs, never the owner's. No worker can be stopped or changed from here.
- No change to hooks or to how agents start.

## Review Focus
- A log line cut in half because the CLI is writing it: read again next time, not lost.
- A subagent resumed after it finished: running again, still one box.
- A log of 100 MB: the second look reads only what is new.
- 100 workers: the diagram stays readable and does not stutter.
- An agent on another computer whose Runner is older: `supported: false`, no error.

### Task 1: Core (branch feat/workers)
**Files:** create `crates/runner/src/workers.rs`; modify `crates/runner/src/ops.rs`, `crates/workspace`, `crates/proto/src/rpc.rs`,
`crates/core/src/call.rs`, `crates/core/src/engine/`, `docs/api.md`.
- [ ] Claude, from `<claude home>/projects/*/<session>.jsonl` and `<session>/subagents/*.{meta.json,jsonl}`. Tests:
  `subagents_hang_under_who_started_them`, `a_background_command_runs_until_its_notification`, `the_newest_step_is_the_activity`,
  `a_half_written_line_is_read_next_time`, `an_unknown_parent_becomes_main`, `unfinished_work_of_an_ended_agent_is_stopped`,
  `the_second_look_reads_only_new_bytes`, `a_resumed_subagent_runs_again`.
- [ ] Codex: only fields confirmed in the source of the installed version (openai/codex, tag of 0.163.0); same tests where they apply. Not confirmed: `supported: false`.
- [ ] Calls through Core, local and remote; an older Runner gives `supported: false`.

### Task 2: Mac app (branch feat/workers-mac)
**Files:** create `SwitchyardKit/WorkersModel.swift` (polling), `SwitchyardKit/WorkersLayout.swift` (pure layout), `Switchyard/WorkersPanel.swift`; modify `AgentPanel`, `CoreClient`, `FakeCore`, `Snapshot.swift`.
- [ ] `WorkersLayout` gives a rectangle for each box and a path for each line. Tests: `boxesNeverOverlap`, `aNewSiblingDoesNotReorderTheOthers`, `finishedOnesFoldAboveSixty`, `aRunningDescendantIsNeverFolded`.
- [ ] `WorkersModel`: tests `asksOnlyWhileOpen`, `anAnswerForAnotherAgentIsDropped`, `aCoreWithoutTheCallSaysSo`.
- [ ] View, details of a box, zoom, drag, fit, fill. Pictures with 1, 5 and 40 workers, light and dark; the terminal's size check covers this panel.

### Task 3: GNOME and KDE, after their side panel. Same layout rules and tests.
