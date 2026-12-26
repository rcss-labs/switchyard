# Telemetry to the owner's collector: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** With one switch, Core sends metrics about all agents (working and waiting time, waits and their reasons, turns, tool calls, subagents, tokens, cost, failures, limits) as OTLP JSON to a collector on the owner's computer, and one command gives the owner that collector with Grafana and a ready dashboard.

**Architecture:** A recorder in memory is told by the two places every change already passes (`Engine::emit_session`, `Engine::hook_event`). One task takes a copy of it every 60 seconds, adds tokens, cost and limits read from the store and from `limits.get`, renders OTLP JSON by hand and posts it with `reqwest`. Everything lives in the new module `crates/core/src/engine/telemetry/`. The three apps draw one Settings page from `Settings.telemetry` and `telemetry.status`.

**Tech stack:** Rust 1.94 (tokio, serde_json, reqwest with rustls, as in the tree; no new crate), Qt 6 / QML, GTK 4 / libadwaita, SwiftUI, Docker with `grafana/otel-lgtm` for the real test.

**Spec:** `docs/superpowers/specs/2026-12-26-otel-export-design.md`, binding for every task. **Contract:** `docs/api.md`, "Telemetry", written by Task 0. Read both first.

As the owner asks of plans, this one has no full code: files, signatures, behaviour, test names and what each test asserts.

## Global constraints

- Off by default. While `Settings.telemetry.on` is false Core opens no connection for this feature and writes no file of it. Only `telemetry.test` may connect then, once, because the owner clicked.
- `emit_session` and `hook_event` never wait for telemetry: the recorder takes one `std::sync::Mutex`, changes numbers and returns. No file, no network, no `await`, no log line with content under that lock.
- What leaves is built only from the values named in the spec's table. A string from an agent (a tool's name, a subagent's type, an agent's name, a repository, a host) reaches a request only through its switch; a tool or type not in the fixed list of built-in ones is `custom` without the switch. Ids of agents and conversations never leave.
- The address is `https`, or `http` to `localhost` or a loopback address, with no user name or password. Redirects are not followed; no proxy is used.
- No new crate and no secret. No header, no key store, no traces, no queue file, no event, no notification: the spec lists them under "Later".
- All changes to the API are additive. A word of a newer version (`own.claude`, `state`) is kept as a string and not refused when read.
- Code that turns an `AgentKind` into a word never lists the kinds without a rest arm: another feature adds a kind at the same time.
- No test uses the owner's running Core, `~/.claude`, `~/.codex`, or a service on the internet. Every test has a home and a data folder in a temporary folder. The stand-in collector listens on `127.0.0.1:0`.
- Test first: write the named tests, see them fail for the expected reason, then implement.
- Rust: `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` are clean at each commit. Cargo tests run with `env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR"`.
- Commits: conventional, say why, with the attribution lines.

## Shared files

Four other features are built at the same time (launcher, calendar, database, opencode). These files are theirs too. **Only Task 0 changes them**, each with the few lines named here, added at the end of a list or beside the last entry of `servers`; after Task 0 no task of this plan opens them again. A task that finds it needs one says so and waits for the coordinator.

| File | What Task 0 adds |
|---|---|
| `docs/api.md` | One section "Telemetry" at the end, and one row in each of the lists of methods and capabilities |
| `crates/proto/src/rpc.rs` | `CAPABILITY_TELEMETRY` and three names in `method` |
| `crates/proto/src/lib.rs` | `pub mod telemetry;` and its re-export |
| `crates/proto/src/model.rs` | One field `telemetry` in `Settings` and one line in its `Default` |
| `crates/core/src/call.rs` | Three variants of `Call`, and their names in the list of the test that knows every method |
| `crates/core/src/engine/mod.rs` | `mod telemetry;`, one field, one capability, three arms in `call`, one `tokio::spawn`, one line in `emit_session` |
| `crates/core/src/engine/hooks.rs` | One line at the top of `hook_event` |
| `crates/core/src/engine/admin.rs` | One line in `settings_save` |
| `crates/store/src/lib.rs` | `mod telemetry;` |
| `crates/yard/src/{lib,commands}.rs` | `pub mod telemetry;`, the subcommand and its three arms |
| `Cargo.lock` | Nothing: no crate is added. A task that would change it stops. |

`crates/core/src/dispatch.rs` and the key store (`crates/secrets/src/stores.rs`) are **not** touched. `crates/runner/src/lib.rs` is not touched: a host's link reaches none of the three methods because they are not in its list.

Shared files of the apps, changed only by that app's task, each with one entry:

| App | Files | What |
|---|---|---|
| KDE | `apps/kde/src/qml/SettingsPage.qml`, `apps/kde/src/CMakeLists.txt`, `apps/kde/tests/CMakeLists.txt`, `apps/kde/src/client/wire.h`, `apps/kde/src/app/appcontroller.{h,cpp}`, `apps/kde/src/testing/fakeserver.cpp` | One row of the menu and one pane; the new files; three method names; one controller; one line that hands `telemetry.*` to `faketelemetry.cpp` |
| GNOME | `apps/gnome/app/src/settings.rs`, `apps/gnome/app/src/main.rs`, `apps/gnome/core/src/lib.rs`, the file of the enum `SettingsPage`, `apps/gnome/Cargo.lock` | One page in the list and one call; `mod` lines; one case. The lock file changes only by the version of `switchyard-proto`, if at all |
| macOS | `apps/macos/Sources/SwitchyardKit/SettingsPages.swift`, `Models.swift`, `apps/macos/Sources/Switchyard/SettingsView.swift`, `apps/macos/Sources/FakeCoreKit/FakeCoreServer.swift` | One case `telemetry = "Telemetry"` (before `disk`), shown only with the capability; one field of `CoreSettings`; one arm; one line that hands `telemetry.*` to `FakeTelemetry.swift` |

The workflow is a file of its own, `.github/workflows/otel.yml`; `ci.yml` and `scripts/ci-changes.sh` are not changed.

## Review focus

Each is pinned by a test in the task named.

1. With defaults, none of twelve marker words (prompt, answer, question, command, file, path, branch, repository, agent name, host, MCP tool, subagent type) is in a request, a preview or `telemetry.json` (Tasks 2, 9).
2. With a collector that never answers, 200 `hook.event` calls take no longer than with telemetry off (Task 9).
3. Off means off: no connection, no file (Tasks 3, 9).
4. An address `http://example.com`, `https://user:pw@host`, `file:///x`, `http://localhost.evil.example` is refused when saved, and a redirect is not followed (Tasks 0, 3).
5. Tokens are counted once across a restart of Core and after hours without the collector (Tasks 4, 9).
6. What a tool sends itself is left out of that tool's agents only, and the overrule wins both ways (Tasks 2, 5, 9).

## Order and models

| Wave | Tasks, side by side | Model |
|---|---|---|
| 0 | S The trial with the container (one hour); 0 The contract | Sonnet for both; Opus reviews 0 before wave 1 starts |
| 1 | 1 Recorder; 2 Rendering; 3 Sender and status; 4 Tokens; 5 The tools' own telemetry; 6 `yard telemetry`; 7 KDE; 8 GNOME; 9 The tests of the whole (written now, green in wave 2); 10 Collector, dashboard, script (needs S) | Sonnet; Haiku for 5 and 6 |
| 2 | Merge 1 to 5; Task 9 goes green; Task 10's script runs three times; Task 11 macOS (Kit and its tests on Linux in wave 1, the app in the one Mac run) | Sonnet |
| 3 | 12 Guide; pictures of the three apps; review of the whole branch and one round of fixes | Haiku for the guide; Fable for the review; Sonnet for the fixes |

All ten tasks of wave 1 run at once. No two tasks change the same file: Task 0 makes every shared line and every module with its stubs. Opus reviews each task as it is done.

---

### Task S: The trial with the container (time-boxed: one hour)

**Model:** Sonnet. **Needs:** nothing. **Decides:** the names in the dashboard's queries, the image's tag, and whether one image is enough for the test.

**Files:** create `docs/telemetry/collector-notes.md` and `docs/telemetry/sample-request.json`.

**Does:** starts the newest released `grafana/otel-lgtm` (by tag and digest, published on `127.0.0.1` only), posts `sample-request.json` with `curl` to `/v1/metrics`, and writes down what it saw. The sample is written by hand from the spec: one resource, one gauge, one running total of whole numbers and one of seconds, one histogram, attributes with a dot and with an underscore, 64-bit numbers as strings.

**Writes down (each with the command and its output):**
- the tag and digest, the ports (4318, 3000, 9090) and how long after a post a query finds the point;
- the answer to the sample and to `{"resourceMetrics":[]}` (status and body);
- for each of the four kinds the exact name of the series in Prometheus and of its labels (`switchyard_agent_time_seconds_total`? dots kept?), and where the resource attributes are (`target_info`, `job`, `instance`);
- the answer to a broken body, to `Content-Type: text/plain`, and to a running total that went down;
- how a dashboard file is put in (`/otel-lgtm/grafana/conf/provisioning/dashboards/…`) and whether it shows after a start.

**Acceptance:** the notes answer the first three points of the spec's "Not verified". If after one hour the image does not take JSON or cannot be asked for its series, the notes say so and name the fallback: `otel/opentelemetry-collector-contrib` with its Prometheus exporter beside plain Prometheus and Grafana in the compose file. Task 10 follows the notes either way. The spec's line about the names is corrected. Commit `docs: what the collector does with Switchyard's figures`.

### Task 0: The contract

**Model:** Sonnet. **Needs:** nothing. Small: types, names, stubs, the shared lines.

**Files:** create `crates/proto/src/telemetry.rs`, `crates/proto/tests/fixtures/telemetry.json`, `crates/core/src/engine/telemetry/{mod,record,builtin,render,send,tokens,own}.rs`, `crates/store/src/telemetry.rs`, `crates/yard/src/telemetry.rs`; modify the files of "Shared files" as the table says.

**Produces in `switchyard_proto::telemetry`:**
- `TelemetrySettings { on: bool, endpoint: String, names: TelemetryNames, own: TelemetryOwn }`, `#[serde(default)]`; default: off, `http://localhost:4318`, all names false, both `auto`.
- `TelemetryNames { agents, repositories, hosts, custom_tools: bool }`; `TelemetryOwn { claude: String, codex: String }` with `OWN_AUTO`, `OWN_SEND`, `OWN_LEAVE`.
- `TelemetryStatus { state: String, problem: Option<String>, last_sent_at: Option<DateTime<Utc>>, last_answer: Option<String>, figures: u32, without_names: bool, next_try_at: Option<DateTime<Utc>>, tools: Vec<TelemetryTool> }` with `STATE_OFF`, `STATE_OK`, `STATE_WAITING`, `STATE_PROBLEM`; `TelemetryTool { agent: AgentKind, sends_itself: bool, why: String, leaves: Vec<String> }` with `LEAVES_TOKENS`, `LEAVES_COST`, `LEAVES_TOOL_CALLS`.
- `TelemetryPreview { path: String, body: String }`; `TelemetryTested { ok: bool, answer: String }`.
- `pub fn endpoint_problem(address: &str) -> Option<&'static str>` and `pub fn endpoint_base(address: &str) -> Option<String>` (scheme, host and port; a path before `/v1` is kept, a trailing `/` and a trailing `/v1/metrics` are cut).
- `method::TELEMETRY_STATUS`, `TELEMETRY_PREVIEW`, `TELEMETRY_TEST`; `CAPABILITY_TELEMETRY = "telemetry"`.

**Produces in Core, as stubs that compile and that the later tasks fill:**
- `telemetry/mod.rs`: `pub(crate) struct Telemetry { recorder: record::Recorder, sender: send::SenderState }`; the types every task shares: `Copy { at, started_at, series… }` as a plain struct of maps keyed by `Key { agent: AgentKind, session: Option<SessionFacts>, … }` (Task 0 writes the fields; they are the spec's table and nothing else), `Leaves { tokens, cost, tool_calls: bool }` per `AgentKind`, `Extra { tokens: Vec<TokenRow>, limits: Vec<LimitRow> }`.
- `impl Engine`: `telemetry_status() -> ApiResult`, `telemetry_preview() -> ApiResult`, `telemetry_test() -> ApiResult` (stubs answer -32005 "not built yet"; `telemetry_status` answers `state: off`); `pub(super) async fn send_loop(engine: Arc<Engine>)` (returns at once); `pub(super) fn settings_problem(now: &TelemetrySettings) -> Option<String>` (real: it calls `endpoint_problem` and knows the three words of `own`).
- The lines in `emit_session` (`self.telemetry.recorder.observe(&shown, now)`, beside the timeline's) and in `hook_event` (`self.telemetry.recorder.hook(&session, &event, self.now())`, first line after the session is found, before the early returns), both calling empty stubs.
- `Store::usage_by_agent_and_model() -> Result<Vec<UsageOfModel>>` as a stub that answers empty; `UsageOfModel { session_id, model, usage: TokenUsage }`.
- `docs/api.md`, section "Telemetry": the types above with one example each, the rules of the address, that `settings.save` with the key `telemetry` replaces it whole, what each state means, that a host's link gets -32601.

- [ ] **Step 1:** Tests in `crates/proto/src/telemetry.rs`: `the_settings_read_as_the_fixture`; `settings_without_telemetry_have_it_off` (a stored `Settings` of today loads; `on` false, the address the default); `a_word_of_a_newer_version_is_kept` (`own.claude = "ask"`, `state = "paused"`); `an_address_is_https_or_this_computer` (taken: `http://localhost:4318`, `http://127.0.0.1:4318/`, `http://[::1]:4318`, `https://otel.example.com`, `https://otel.example.com/otlp`; refused: empty, `http://example.com`, `http://localhost.evil.example`, `http://127.0.0.1.evil.example`, `https://user:pw@host`, `file:///x`, `localhost:4318`, an address with a line break, with `?` or `#`, 2049 characters); `the_base_ends_before_v1` (`…:4318/v1/metrics` and `…:4318/` both give `…:4318`). In `crates/core/tests/server.rs` or beside the existing test of method names: `telemetry_calls_are_known`, `a_host_link_cannot_reach_telemetry`, `settings_refuse_an_address_that_is_not_allowed`, `ping_names_the_capability`.
- [ ] **Step 2:** They fail to compile: the names are missing.
- [ ] **Step 3:** Implement the types, the stubs and the shared lines; write the section of `docs/api.md`.
- [ ] **Step 4:** `cargo test -p switchyard-proto`, `cargo check --workspace --all-targets`, `cargo test -p switchyard-core --test server --test remote` pass.
- [ ] **Step 5:** Commit `feat(proto): describe telemetry to the owner's collector`.

**Acceptance:** every later task compiles alone against the stubs, and none needs a shared file.

### Task 1: The recorder

**Model:** Sonnet. **Needs:** Task 0. **Files:** `crates/core/src/engine/telemetry/record.rs` (tests in the same file).

**Signatures:** `Recorder::new(started_at)`; `observe(&self, session: &Session, now: DateTime<Utc>)`; `hook(&self, session: &Session, event: &HookEvent, now)`; `copy(&self, now, alive: &[String]) -> Copy` (`alive` are the ids of the agents that still exist; what the others added is folded into totals without their names, and they are forgotten).

**Behaviour:**
- State of an agent for time and for the gauge: `limit` when `limit_stop` is set, else by `state`: `preparing`, `working` (`Running`), `waiting`, `review`; `Done` and `Failed` count in the gauge only. Time is added to the state an agent was in, at each `observe` and at each `copy`.
- A wait: from becoming `WaitingOnMe` to leaving it, into the histogram by reason: `question` when `session.question` is set, `your_turn` for the reason `Question` without one, `terminal`, `interrupted`. A wait that was already going on when Core started is not put in.
- A turn (events of the agent itself, not of a subagent, told apart as `questions::agent_of` does): begins with `UserPromptSubmit`, ends with `Stop` (`ok`), `StopFailure` (`error`, and one `failures{kind=turn}`) or `Interrupt` (`interrupted`); its length and its number of tool calls go into the two histograms. A second `UserPromptSubmit` without an end begins anew and records nothing for the first.
- `PostToolUse` and `PostToolUseFailure`: one tool call by `tool_name`, `failed` for the second. `SubagentStart`: one subagent by `agent_type`. The names are kept as they came; Task 2 decides what leaves. At most 200 different names that are not built in are kept in each of the two; further ones count as `other`.
- An agent becoming `Failed`: one `failures{kind=agent}`. `limit_stop` becoming set: one `limit.stops`.
- For each agent it keeps the facts Task 2 may show: kind, name, host, the last part of `repo_path`.
- Buckets, fixed: seconds `1, 5, 15, 30, 60, 120, 300, 600, 1800, 3600, 7200, 14400`; tool calls `0, 1, 2, 5, 10, 20, 50, 100, 200`.

**Tests:** `time_goes_to_the_state_an_agent_was_in`; `a_limit_stop_is_its_own_state`; `a_wait_is_measured_by_its_reason` (the four); `a_wait_from_before_the_start_is_not_measured`; `a_turn_is_from_the_message_to_the_stop` (the three outcomes); `a_subagents_stop_ends_no_turn`; `tool_calls_are_counted_by_name_and_failure`; `the_201st_custom_name_is_other`; `a_failed_agent_and_a_failed_turn_are_two_kinds`; `a_removed_agents_part_stays_in_the_totals` (a total after `copy` without it is not smaller); `a_copy_changes_nothing` (two copies at the same time are equal); `an_unknown_event_and_an_unknown_kind_are_taken`.

**Acceptance:** `cargo test -p switchyard-core telemetry::record`. No `await`, file or network in the file.

### Task 2: Rendering OTLP

**Model:** Sonnet. **Needs:** Task 0. **Files:** `crates/core/src/engine/telemetry/render.rs`, `builtin.rs`, test fixture `crates/core/tests/fixtures/telemetry_request.json`.

**Signatures:** `render(copy: &Copy, extra: &Extra, names: &TelemetryNames, leaves: &BTreeMap<AgentKind, Leaves>, resource: &Resource) -> Rendered { body: String, figures: u32 }`; `render_within(…, most_bytes: usize) -> (Rendered, without_names: bool)`; `Resource { version, installation_id, os }`; `builtin::is_tool(name) -> bool`, `builtin::is_subagent(name) -> bool` (fixed lists of the tools and subagent types Claude Code and Codex ship; a name beginning with `mcp__` is never built in).

**Behaviour:** one `resourceMetrics` with one scope `switchyard`; the metrics, units and attributes of the spec's table, with the descriptions given there ("estimated" for cost). Running totals: `aggregationTemporality` 2 and `isMonotonic` true, `startTimeUnixNano` the recorder's start. 64-bit numbers and times as decimal strings, seconds and dollars as numbers. Series in a fixed order (sorted), so that two renders of one copy are equal byte for byte. Names: without `agents`, the series of all agents with the same other attributes are one sum; with it each carries `agent_name`; the same for `repository` and `host` (`local` or `host` without the switch). A tool or type that is not built in is `custom` without `custom_tools`. For a kind whose `Leaves` says so, tokens, cost or tool calls and subagents of that kind's agents are not in the body at all. `render_within` renders again without `agents` when the first body is larger than `most_bytes`.

**Tests:** `a_request_reads_as_the_fixture`; `two_renders_of_one_copy_are_the_same_bytes`; `big_numbers_are_strings_and_totals_say_so`; `without_names_agents_are_summed` and `each_switch_lets_through_its_own_name_only` (a table over the four switches with marker words); `a_custom_tool_is_custom` and `an_mcp_tool_is_never_built_in`; `what_a_tool_sends_itself_is_left_out_of_its_agents_only` (Claude leaves tokens and cost, Codex's stay; time and waits of both stay); `codex_keeps_its_cost`; `a_request_that_is_too_large_loses_the_names_of_agents`; `nothing_but_the_tables_attributes_is_in_a_request` (every attribute key of the body is in a fixed list); `no_id_of_an_agent_is_in_a_request`.

**Acceptance:** `cargo test -p switchyard-core telemetry::render`.

### Task 3: The sender, the status, Test and the preview

**Model:** Sonnet. **Needs:** Task 0 (it calls the stubs of 1, 2, 4 and 5 through their signatures). **Files:** `crates/core/src/engine/telemetry/send.rs`, `mod.rs` (the three `impl Engine` functions; no type of Task 0 changes); test `crates/core/tests/telemetry_send.rs` with the stand-in `crates/core/tests/common/collector.rs`.

**Signatures:** `send_loop(engine)`; `SenderState` (last time, last answer, the pace, the client); `fn outcome(status: u16, retry_after: Option<&str>, body: &str, now) -> Outcome { state, problem, wait }` (pure); `fn client() -> reqwest::Client` (10 seconds, no redirect, no proxy).

**Behaviour:**
- Every 60 seconds, and at once when the setting changes: if `on`, take the copy, `Extra` (tokens of Task 4, limits read from what `limits_get` answers), the findings of Task 5, render within 1 MB, post to `<base>/v1/metrics` with `Content-Type: application/json`.
- 200: `ok`; a body with `partialSuccess.rejectedDataPoints` above 0: `ok` with the problem text of the spec; nothing is sent again.
- Any other answer or none: `waiting` (no answer, 408, 429, 502, 503, 504) or `problem` (the rest), with the sentence of the spec's table; the next try after 60 seconds doubling to 10 minutes, or after `Retry-After` (seconds or a date; at most 10 minutes). A success sets the pace back.
- The collector's text is cut to 200 characters, control characters removed.
- `telemetry.preview`: the body the next send would have, built now, with nothing sent and nothing written; works while off. `telemetry.test`: posts `{"resourceMetrics":[]}` to the saved address, also while off, and answers the status and the first 200 characters. `telemetry.status`: as the contract says.
- Off: the loop sleeps; no client is built.

**Tests (stand-in):** `on_sends_to_v1_metrics_within_a_tick` (with the clock of the tests); `off_opens_no_connection` (the stand-in saw none after three ticks); `every_answer_has_its_sentence` (a table over the spec's rows, on `outcome`); `the_pace_doubles_and_a_success_resets_it`; `retry_after_is_kept_and_capped`; `a_redirect_is_not_followed` (302 to a second stand-in that must see nothing); `a_partial_success_is_not_sent_again`; `a_collector_that_never_answers_is_given_up_after_ten_seconds`; `the_preview_sends_nothing_and_works_while_off`; `test_says_what_the_collector_answered`; `the_collectors_text_is_cut_and_plain`; `a_changed_address_is_used_at_the_next_send`.

**Acceptance:** `cargo test -p switchyard-core --test telemetry_send`.

### Task 4: Tokens and cost

**Model:** Sonnet. **Needs:** Task 0. **Files:** `crates/store/src/telemetry.rs`, test `crates/store/tests/telemetry.rs`; `crates/core/src/engine/telemetry/tokens.rs`.

**Signatures:** `Store::usage_by_agent_and_model() -> Result<Vec<UsageOfModel>>` (all days summed, one row for each agent and model; a read only, no new table); `Counted::load(data_dir) -> Counted`, `Counted::installation_id(&mut self) -> String` (made once, random), `Counted::grow(&mut self, now_totals: &[UsageOfModel], kinds: &HashMap<String, AgentKind>) -> Vec<TokenRow>` (adds the growth to running totals by kind, model and type, and gives them), `Counted::save(&self) -> io::Result<()>`.

**Behaviour:** `<data>/telemetry.json` holds the id and, for each agent and model, the totals last counted. It is written with a new file and a rename, mode 600, only by the sender and only while the switch is on. The first look after switching on counts nothing and remembers the totals of then. A total that became smaller (a shortened log) counts nothing and is remembered. An agent that is gone is dropped from the file; its part stays in the running totals. A file that cannot be read counts as a first look. Running totals themselves are in memory and begin at zero with each start of Core; the growth since the file was written is added at the first look after a start.

**Tests:** `usage_is_summed_over_days_by_agent_and_model`; `the_first_look_counts_nothing`; `growth_is_counted_once`; `a_restart_counts_what_grew_meanwhile_and_nothing_twice`; `a_smaller_total_counts_nothing`; `a_broken_file_is_a_first_look`; `the_file_names_no_agent_by_name` (ids and models only); `the_id_stays_the_same`.

**Acceptance:** `cargo test -p switchyard-store --test telemetry` and `cargo test -p switchyard-core telemetry::tokens`.

### Task 5: Finding the tools' own telemetry

**Model:** Haiku (a table of cases, no decision). **Needs:** Task 0. **Files:** `crates/core/src/engine/telemetry/own.rs` (tests in the file).

**Signatures:** `fn claude(settings_json: Option<&str>, env: &BTreeMap<String, String>) -> Finding`; `fn codex(config_toml: Option<&str>) -> Finding`; `Finding { sends_itself: bool, why: String, leaves: Leaves }`; `fn decide(found: Finding, overrule: &str) -> Finding` (`send`: leaves nothing; `leave`: leaves tokens, tool calls and, for Claude Code, cost; another word is `auto`); `fn look(home: &Path, programs: &Programs, env) -> [Finding; 2]` reads `settings.json` and `config.toml` of the tools' homes, at most 1 MB each, following what `cfg.programs.claude_home` and `codex_home` give.

**Behaviour:** the three rows of the spec's "Not twice". On means the variable is `1` or `true`. An exporter is named when the variable is set and not empty or `none` (one of a comma list is enough). The `env` of the settings file wins over Core's environment. A file that is missing, too large or does not parse: "does not send its own", with why. `why` names the file or "the environment" and the key, never a value.

**Tests:** `claude_with_a_metrics_exporter_leaves_tokens_and_cost`; `claude_with_a_logs_exporter_leaves_tool_calls`; `claude_switched_on_without_an_exporter_sends_nothing_itself`; `the_settings_file_wins_over_the_environment`; `codex_with_an_exporter_leaves_tokens_and_tool_calls_but_not_cost`; `codex_with_none_or_without_the_section_sends_nothing_itself`; `a_broken_file_is_not_sending`; `the_overrule_wins_both_ways`; `why_holds_no_value_of_the_file`.

**Acceptance:** `cargo test -p switchyard-core telemetry::own`. If a case is not in this table, the task stops and asks.

### Task 6: `yard telemetry`

**Model:** Haiku. **Needs:** Task 0. **Files:** `crates/yard/src/telemetry.rs`, test `crates/yard/tests/telemetry.rs`.

**Behaviour:** `yard telemetry status [--json]` prints the state, the last send, the problem and one line for each tool; `preview` prints the body as it is; `test` prints the answer and exits 1 when `ok` is false. A Core without the capability: "This Switchyard has no telemetry." and exit 2. Help text for all three.

**Tests (against the fake Core of the existing `cli.rs` tests):** `status_says_off`; `status_shows_a_problem_and_the_tools`; `preview_prints_the_body_unchanged`; `test_fails_with_the_collectors_answer`; `an_older_core_is_said_plainly`.

**Acceptance:** `cargo test -p switchyard-yard --test telemetry`.

### Task 7: The page in KDE

**Model:** Sonnet. **Needs:** Task 0. **Files:** create `apps/kde/src/models/telemetry.{h,cpp}`, `apps/kde/src/qml/TelemetryPane.qml`, `apps/kde/src/testing/faketelemetry.cpp`, `apps/kde/tests/tst_telemetry.cpp`; the one-entry changes of "Shared files".

**Behaviour:** the page of the spec's drawing, built from the existing rows (`SwitchRow`, `SettingRow`, `EntryField`, `Dropdown`). The switch, the address, the four names and the two overrules are a draft of `settings.telemetry`, saved by the page's own save bar with the key `telemetry` only; an address Core refuses shows Core's sentence beside the field. `TelemetryController` asks `telemetry.status` when the page is shown, after a save, after Test, and every 10 seconds while shown. "Show what would be sent" opens a dialog with the body in a fixed-width font, to select and copy. The menu row is there only with the capability.

**Tests:** `the_page_is_offered_only_with_the_capability`; `a_save_sends_telemetry_and_nothing_else`; `a_refused_address_is_said_beside_the_field`; `the_status_line_says_each_state` (off, ok, waiting with the next try, problem); `a_tool_that_sends_its_own_says_what_is_left_out`; `test_shows_the_answer`; `the_preview_is_shown_as_it_came`; `status_is_not_asked_while_the_page_is_hidden`.

**Acceptance:** `tst_telemetry` and the existing `tst_qml`, `tst_wire` pass in the build container; a picture of the page in `apps/kde/screenshots/`.

### Task 8: The page in GNOME

**Model:** Sonnet. **Needs:** Task 0. **Files:** create `apps/gnome/core/src/telemetry.rs` (the words of the page, with its tests), `apps/gnome/app/src/telemetry_page.rs`, `apps/gnome/app/src/telemetry_tests.rs`; the one-entry changes of "Shared files".

**Behaviour:** as Task 7, with `adw::PreferencesGroup`, `adw::SwitchRow`, `adw::EntryRow` and `adw::ComboRow`; the types come from `switchyard-proto`. `core/src/telemetry.rs` holds the pure part: `status_line(&TelemetryStatus, now) -> String`, `tool_lines(&TelemetryTool) -> (String, String)`, `changed(draft, stored) -> bool`.

**Tests:** the same eight cases as Task 7 under the same names, the words in `core`, the widgets in `app`.

**Acceptance:** `cargo test` in `apps/gnome` passes in the build container; a picture in `apps/gnome/screenshots/`.

### Task 9: The tests of the whole

**Model:** Sonnet. **Needs:** Task 0 to be written; Tasks 1 to 5 merged to pass. **Files:** `crates/core/tests/telemetry.rs` (it uses `common/collector.rs` of Task 3 only after the merge; until then a copy of ten lines of its own).

**Tests, each with a whole Core in a temporary folder, the fake agent and the stand-in:**
- `nothing_private_leaves_with_the_defaults`: an agent whose prompt, last answer, question, command, file, path, branch, repository, name, host, MCP tool and subagent type each hold their own marker word works through two turns; no marker is in any request, in the preview or in `telemetry.json`.
- `each_switch_lets_through_its_own_marker_only`: four runs.
- `a_collector_that_never_answers_delays_no_hook`: 200 `hook.event` calls with telemetry on and a stand-in that accepts and never answers take no more than 1.5 times the same with telemetry off, and none longer than 50 ms more.
- `away_and_back_brings_the_totals_whole`: three ticks without the collector, then one with: the totals equal what the agent did.
- `a_restart_counts_tokens_once`: usage grows, Core stops, usage grows, Core starts: the sum of what the collector could add up is the growth, once.
- `off_writes_no_file_and_opens_no_connection`, and `the_preview_works_while_off`.
- `what_claude_sends_itself_is_left_out_of_claudes_agents`: a home with the two variables in `settings.json`, one Claude and one Codex agent; then with `own.claude = send`; then a host's agent.
- `a_removed_agent_takes_nothing_out_of_a_total`.

**Steps:** written in wave 1 and seen to fail because the stubs send nothing; green after the merge of 1 to 5, without a test being changed. A test that has to change is reported with why.

**Acceptance:** `cargo test -p switchyard-core --test telemetry` three times in a row.

### Task 10: The collector, the dashboard and the real test

**Model:** Sonnet. **Needs:** Task S for the names; Tasks 1 to 5 merged for the run. **Files:** create `docs/telemetry/compose.yaml`, `docs/telemetry/dashboards.yaml`, `docs/telemetry/grafana-dashboard.json`, `scripts/telemetry-real.sh`, `crates/core/tests/telemetry_real.rs` (`#[ignore]`, as `docker_real.rs`), `.github/workflows/otel.yml`.

**Behaviour:**
- `compose.yaml`: the image and digest of Task S, ports published on `127.0.0.1` only (4318, 3000), a named volume for `/data`, the dashboard and its provider file mounted where Task S found, a health check, limits for memory and CPU.
- The dashboard: agents by state; working and waiting time an hour; waits by reason (count and the 50th and 90th hundredth); turns and their length; tokens and cost by model; tool calls by tool, failed apart; failures; limits used. Every query uses `increase()` or `rate()` on totals and the names Task S wrote down. No panel needs a name switch; a row "By agent" and "By repository" shows data only with the switch on and says so in its description.
- `scripts/telemetry-real.sh` (`set -euo pipefail`, help text, exit codes; `--keep` leaves the container): starts the compose file under a project name of its own, waits for health, runs `telemetry_real` with the address in `SWITCHYARD_TEST_OTLP` and Prometheus' in `SWITCHYARD_TEST_PROMETHEUS`, then asks Grafana for every query of the dashboard and fails for one without a row, then removes its own containers and volume.
- `telemetry_real.rs`: a Core with the fake agent does a fixed piece of work (two turns, three tool calls of which one fails, one subagent, one wait of each reason, a known number of tokens), sends twice, and asks Prometheus for each metric of the spec's table: there, with the expected value and labels; `telemetry.test` says `ok`; no marker word is in any label value Prometheus returns.
- `otel.yml`: every night and by hand, as `yumdrake.yml` is; actions pinned by hash; never on a Mac.

**Tests:** `the_real_collector_takes_every_metric`; `test_is_answered_ok_by_the_real_collector`; `no_marker_reaches_prometheus`; in the script, `every dashboard query gives a row`.

**Acceptance:** the script passes three times in a row on Linux; `docker compose -f docs/telemetry/compose.yaml config` is clean; the dashboard opens with data (a picture in `docs/telemetry/`).

### Task 11: The page in macOS

**Model:** Sonnet. **Needs:** Task 0. **Files:** create `apps/macos/Sources/SwitchyardKit/Telemetry.swift`, `apps/macos/Tests/SwitchyardKitTests/TelemetryTests.swift`, `apps/macos/Sources/Switchyard/TelemetryPage.swift`, `apps/macos/Sources/FakeCoreKit/FakeTelemetry.swift`, `apps/macos/Tests/SwitchyardAppTests/TelemetryPageTests.swift`; the one-entry changes of "Shared files".

**Behaviour:** `Telemetry.swift` (pure Swift, tested on Linux): `TelemetrySettings`, `TelemetryStatus`, `TelemetryTool` as the wire has them, keeping unknown words; `TelemetryPageModel` with `statusLine(now:)`, `toolLines(_:)`, the draft and what a save sends; the three calls of the client. `TelemetryPage.swift`: the page of the drawing in the style of the other Settings pages, with their save bar (`SettingsDrafts`). The fake Core answers the three methods and keeps `telemetry` in its settings.

**Tests:** in Kit, on Linux: `settingsReadAsTheFixture` (the fixture of Task 0), `aWordOfANewerVersionIsKept`, `thePageIsOfferedOnlyWithTheCapability`, `theStatusLineSaysEachState`, `aToolThatSendsItsOwnSaysWhatIsLeftOut`, `aSaveSendsTelemetryAndNothingElse`. In the app, on the Mac: `thePageShowsARefusedAddressBesideTheField`, `thePreviewIsShownAsItCame`, `thePageFitsTheSmallestWindow`.

**The Mac is one computer for all five features.** Kit and its tests are written and pass on Linux in wave 1 (`swift test --filter SwitchyardKitTests` in the Linux Swift container). The app tests and the picture are done in **one run at the end, together with the other features**, on the coordinator's branch that holds all of them: this task hands over its files and the names of its app tests and does not ask for the Mac itself.

**Acceptance:** Kit tests green on Linux; in the shared Mac run `make test` is green and there is a picture of the page.

### Task 12: The guide

**Model:** Haiku. **Needs:** Tasks 7, 8, 10. **Files:** `docs/telemetry.md`; one line in `README.md`'s list of documents (the coordinator adds it, the file is shared).

**Says:** what is sent and what never is (the spec's "Safety", in the same words); how to start the collector (`docker compose -f docs/telemetry/compose.yaml up -d`), where Grafana is and that its login is the standard one of a container that listens on this computer only; the switch; the four names; the tools' own telemetry and the overrule; what each sentence of a failure means; how to reach a service on the internet through the collector (one paragraph, no ready configuration); how to stop and remove it. No claim that was not seen in Task S or Task 10.

**Acceptance:** every command of the guide was run as written.

## Done

- Tasks 9 and 10 pass three times; the suites of Rust, KDE and GNOME are green; the shared Mac run is green.
- The review of the whole branch (Fable) checked the six points of "Review focus" by running their tests, not by reading.
- This app has agents, and this change gives none of them a new tool, permission or channel, so `/agentic-top10-review` is not needed for it; the coordinator may still offer the owner a review of the diff before the release that carries it.
- The owner started the collector and saw their own agents on the dashboard. That last step needs the owner: Docker on their computer, the switch in Settings, and a look at `http://localhost:3000`.
