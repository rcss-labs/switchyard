# Answer questions from the orange bar: implementation plan

**Goal and contract:** `docs/superpowers/specs/2026-12-23-answer-questions-design.md`. Its Contract is binding for every task.

## Global constraints
- Test first; no real Claude or Codex, no owner's data, Keychain or installation in tests.
- Nothing decides for the owner: without a click a hook prints nothing. A failure anywhere leaves the terminal usable as today.
- Texts of an agent are plain text, never markup. The terminal's size never changes because of the dropdown.

## Review focus
- An answer sent just as the question was answered in the terminal: refused with -32009, never applied to the next one.
- Two subagents asking at the same time, answered in either order.
- Core restarting while a hook waits. An older Runner on another computer.
- Text with line breaks, quotes, emoji, control characters (removed, except tab and newline).
- Two parallel identical commands: one `PostToolUse` ends one question.

### Task 1: Core, Runner, yard (feat/answer-questions)
`crates/proto`, `crates/core/src/engine/{hooks,monitor}.rs` and a new `questions.rs`, `crates/yard`, `crates/runner`, `crates/workspace/src/reporting.rs`, `docs/api.md`, `docs/direct-terminal.md`.
### Task 2: Mac app (feat/answer-questions-mac), against the fake Core from the contract
### Task 3: GNOME, KDE, after the owner has seen the Mac pictures; same behaviour and tests
### Task 4: the three together against a real Core, then a real Claude and Codex
