# Servers of an Agent Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The owner gives one agent servers by name in its right-hand menu; the agent runs commands there with `yard connect NAME`, and the owner opens an RDP desktop with one click, without the agent ever being shown a password.

**Architecture:** Core keeps the list (a table of its own), the accepted keys and, in the system's key store, the secrets. `yard connect` runs the `ssh` of the computer the agent is on; two helpers of `yard`, started by `ssh` itself, ask Core for the accepted host key and for the password. A host's Runner passes those questions on. For RDP, `yard` reads the certificate itself and uses FreeRDP where it is installed. The three apps draw one panel from one answer, `servers.list`.

**Tech stack:** Rust 1.94 (tokio, serde, rusqlite, rustls as already in the tree), OpenSSH 8.5 or newer, FreeRDP 2 or 3 (optional), Qt 6 / QML, GTK 4 / libadwaita, SwiftUI, Docker and QEMU/KVM for the tests.

**Spec:** `docs/superpowers/specs/2026-12-26-agent-servers-design.md`, binding for every task. **Contract:** `docs/api.md`, "Servers". Read both first.

As the owner asks of plans, this one has no full code: it gives files, signatures, behaviour, test names and what each test asserts.

## Global constraints

- A secret is never in argv, an environment variable, a file, a log, a `Debug` output, an error text, a notice, an event or an answer other than that of `servers.secret`. Types that hold one are `Secret`.
- `StrictHostKeyChecking=yes` in every `ssh` this feature starts. No `accept-new`, no `no`, no `ssh-keyscan` into a file that is then trusted.
- Nothing is sent to a server whose key or certificate the owner did not accept through `servers.accept_key`.
- The owner's `~/.ssh` is never written and never read by Switchyard's own code. The owner's key store holds only what `servers.save` put there, under `switchyard-server`.
- No test uses the owner's `~/.ssh`, key store, ssh-agent or running Core (`/run/user/1000/switchyard.sock`). Every test has a home, a socket and a data folder in a temporary folder, and `SSH_AUTH_SOCK` unset. Tests that start `ssh` at all use the stand-in (`SWITCHYARD_SSH`) or run inside a container or a virtual machine.
- A user name, address, name or path is one argument, or refused: never an option of `ssh` or FreeRDP, never part of a shell line.
- An agent, and a host's link, can never add, change or remove a server or accept a key.
- Text from a server reaches no notice, no panel and no instruction of an agent.
- All changes to the API are additive. No version is bumped by a task; `SERVERS_BROUGHT_IN` is set by the coordinator to the release that carries this.
- Test first: write the named tests, see them fail for the expected reason, then implement.
- Rust: `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` are clean at each commit. Cargo tests run with `env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR"`.
- Commits: conventional, say why, with the attribution lines.

## Review focus

Each is pinned by a test in the task named.

1. The password of a server is found nowhere but in the key store stand-in and the pipe to `ssh`: not in what the stand-in `ssh` recorded of its arguments and environment, not in Core's log, not in any answer but one (Tasks 3, 6, 11).
2. A server whose key is new or changed gets no password, also when `servers.secret` is called by hand (Tasks 6, 11).
3. An agent tries a wrong password ten times: the server sees one login (Tasks 6, 11).
4. An address `-oProxyCommand=…`, a user `-l root`, a name `../x`, a key file `-i`: refused when saved, and one argument if they ever reach `yard` (Tasks 0, 3).
5. A session of host A asks for a server of host B, or of Core's computer: -32001 (Task 6).
6. The agent is finished, removed, or its host forgotten: its entries are gone from the key store, also when the key store failed at that moment (Task 7).
7. A server is removed while a connection is open: it ends within 20 seconds (Tasks 3, 11).

## Order and models

| Wave | Tasks, side by side | Model |
|---|---|---|
| 0 | 0 The contract | Sonnet; reviewed by Opus before anything else starts |
| 1 | 1 Store; 2 Key store; 3 `yard` and SSH; 4 `yard` and RDP; 5 Runner; 8 KDE; 9 GNOME; 10 macOS; 11 Container test (the script); 12 Virtual machines | Sonnet; Haiku for 1 and 2 |
| 2 | 6 Core: list, keys, secrets; 7 Core: try, life, what agents are told. They start as soon as 1 and 2 are merged, and need nothing else of wave 1. | Sonnet; Opus reviews 6 with care for who gets a secret |
| 3 | 13 Guide and notes; the container test green three times; the runs on the virtual machines; pictures of the three apps | Haiku for the docs, Sonnet |
| 4 | Review of the whole branch, then one round of fixes. Before the merge, offer the owner `/agentic-top10-review` on the diff: it changes what agents can reach. | Fable; Sonnet |

Every task has a worktree and a branch `servers/tN-name` from `feat/agent-servers`, which only the coordinator merges into. Opus reviews each task as soon as it is done. No two tasks change the same file: Task 0 makes every shared file and every module with its stubs, and after it each file below belongs to one task. A task that finds it needs another's file says so and waits.

---

### Task 0: The contract

**Files:** create `crates/proto/src/servers.rs`, `crates/proto/tests/fixtures/servers.json`, `crates/core/src/engine/servers/{mod,book,keys,secret,check,life,told}.rs`, `crates/store/src/servers.rs`, `crates/secrets/src/servers.rs`, `crates/yard/src/{servers,connect,askpass,rdp,rdp_open}.rs`; modify `crates/proto/src/{lib,rpc}.rs`, `crates/core/src/call.rs`, `crates/core/src/engine/mod.rs`, `crates/store/src/lib.rs` (the module and the table), `crates/secrets/src/lib.rs`, `crates/yard/src/{lib,commands}.rs` and `crates/yard/Cargo.toml` (rustls, sha2, base64 as the workspace has them), `crates/runner/src/{lib,ops}.rs` (the method names and the op, as stubs), `docs/api.md` (the pointers: `system.ping`, the list of events, the table of notices).

**Produces:**
- `Server`, `ServerInput`, `Servers`, `HostKey`, `KeyPrint`, `ServerProblem { kind: String, text: String }`, `RdpProgram { name, takes_password }` as in `docs/api.md`. `protocol`, `auth`, `state`, `host_key.state`, `problem.kind` and `outcome` are `String` on the wire with constants beside them (`PROTOCOL_SSH`, `AUTH_KEY_FILE`, …), so that a word from a newer version is kept and not refused when read.
- `method::SERVERS_*` for the nine methods; `Event::ServersChanged { session_id }`; `NoticeKind::ServerNeedsYou`; `CAPABILITY_SERVERS`.
- `Call` variants with params `ServersList { session_id }`, `ServersSave { session_id, server, secret: Option<String>, forget_secret: bool }`, `ServersRef { session_id, id }`, `ServersAccept { session_id, id, fingerprint }`, `ServersSecret { session_id, id, prompt }`, `ServersHostKey { session_id, id, asked, key_type, key }`, `ServersResult { session_id, id, revision, outcome, detail }`. All nine answer `session_id()` for host scoping. `Debug` of `ServersSave` prints no secret.
- `validate()` holds every rule of "servers.save" that needs no stored state: name, address, port, user, key file, protocol, `auth`, the size of `secret`, `asked`, `key`, `prompt`.
- `switchyard_runner::AGENT_METHODS` gains `servers.list`, `servers.secret`, `servers.host_key`, `servers.result`; `Op::ServerCheck { session_id, name }` and `Workspace::server_check(&self, session_id: &str, name: &str) -> Result<i32, OpError>`, answering "not built" until Task 5.
- Stubs with the signatures of Tasks 1 to 7, so that every later task compiles alone. Until wave 2, `servers.list` answers an empty list with `usable: false` and the others refuse with -32005.

- [ ] **Step 1:** Tests: `a_servers_answer_reads_as_the_fixture` (an SSH server of each `auth`, one `needs_you` with an offered key, one `changed`, one RDP, one with a protocol `winrm` that is kept); `a_word_of_a_newer_version_is_kept`; `a_name_is_letters_digits_and_three_signs` (a table: `db1`, `a.b-c_d`, 40 letters; refused: empty, 41, `-x`, `.x`, `a b`, `a/b`, `ä`, a line break); `an_address_is_never_an_option_or_a_pair` (`-oProxyCommand=x`, `user@host`, `host:22`, `ssh://h`, `a b`, 254 letters refused; `::1`, `fe80::1%eth0`, `db.internal`, `bastion_alias` taken); `a_user_and_a_key_file_are_one_plain_argument`; `auth_must_fit_the_protocol`; `a_secret_is_not_in_debug_output`; `every_servers_call_names_its_session`; `a_host_link_knows_four_of_the_methods`.
- [ ] **Step 2:** They fail to compile: the names are missing.
- [ ] **Step 3:** Implement. Add the pointers to `docs/api.md`; the section "Servers" is there already and is not changed without the coordinator.
- [ ] **Step 4:** `cargo test -p switchyard-proto`, `cargo check --workspace --all-targets`, and the existing `-p switchyard-core --test remote` pass.
- [ ] **Step 5:** Commit `feat(proto): describe the servers of an agent`.

### Task 1: What Core must remember

**Files:** `crates/store/src/servers.rs`; test `crates/store/tests/servers.rs`.

**Produces** (table `session_servers (session_id, id, position, data)` and `server_secret_leftovers (account)`, made as `item_jobs` is, so an older version still opens the file):
- `StoredServer { session_id, id, position: i64, data: String }`; `data` is Core's own JSON (the `Server`, and the accepted and offered key in full).
- `Store::servers_of(session_id) -> Vec<StoredServer>` in the order added; `put_server(&StoredServer)`; `delete_server(session_id, id) -> bool`; `delete_servers_of(session_id) -> Vec<String>` (the ids); `sessions_with_servers() -> Vec<String>`.
- `Store::note_secret_leftover(account)`, `secret_leftovers() -> Vec<String>`, `clear_secret_leftover(account)`.

- [ ] **Step 1:** Tests: `servers_come_back_in_the_order_added_after_a_reopen`; `a_changed_server_keeps_its_place`; `deleting_a_sessions_servers_answers_their_ids`; `a_leftover_is_kept_until_cleared`; `an_older_file_gets_the_tables` and `the_schema_version_is_unchanged`.
- [ ] **Step 2:** They fail to compile. **Step 3:** Implement. **Step 4:** `cargo test -p switchyard-store` passes.
- [ ] **Step 5:** Commit `feat(store): keep the servers of a session`.

### Task 2: Secrets in the key store

**Files:** `crates/secrets/src/servers.rs`; tests in it.

**Produces**, on `Broker`, under the service `switchyard-server` (KDE Wallet folder of that name) in the store connector tokens use:
- `server_secret(&self, account: &str) -> Result<Option<Secret>, SecretsError>`, `set_server_secret(&self, account, Secret)`, `delete_server_secret(&self, account)` (one that is not there is no error), `secret_store_name(&self) -> &'static str` ("Keychain", "KWallet", "your keyring").
- `server_account(session_id, server_id) -> Option<String>`: `SESSION.SERVER`, `None` unless both are letters, digits and `-`.

- [ ] **Step 1:** Tests, with the stand-in runner and keychain: `a_secret_is_stored_read_and_deleted`; `the_value_goes_to_the_store_on_stdin_never_as_an_argument`; `servers_have_a_service_of_their_own` (a credential and a connector token of the same name are not touched); `deleting_what_is_not_there_is_fine`; `an_account_that_is_not_two_plain_ids_is_refused`; `a_locked_store_is_an_error_without_the_value`.
- [ ] **Step 2:** `cargo test -p switchyard-secrets servers`: fails to compile. **Step 3:** Implement with `store_in`, `lookup` and `remove_from`. **Step 4:** `cargo test -p switchyard-secrets` passes.
- [ ] **Step 5:** Commit `feat(secrets): keep a server's password in the key store`.

### Task 3: `yard servers`, `yard connect` and the two helpers

**Files:** `crates/yard/src/{servers,connect,askpass}.rs`, `crates/yard/src/commands.rs` (the commands `Servers`, `Connect`, and `Servers Open`, which calls Task 4's function), `crates/yard/src/lib.rs` (the helper is looked for before the arguments are parsed); create `crates/yard/tests/connect.rs` and `crates/yard/tests/fixtures/fake-ssh.sh`.

**Consumes:** the four methods by the contract, served in tests by a small stand-in Core on a temporary socket; `rdp::check` of Task 4 by its signature.
**Produces:**
- `servers::list(ctx, session, json, out)`: the table of the spec, or `Servers` as JSON.
- `connect::ssh_command(server: &Server, attempt: &str, yard: &Path, command: &[String], terminal: bool) -> Result<SshCommand, Failure>`, pure; `SshCommand { args: Vec<String>, env: Vec<(String, String)> }`. Exactly the options of `docs/api.md`. `KnownHostsCommand` is one argument whose value is the quoted path of `yard`, then `servers host-key ID ATTEMPT %H %t %K`; a `yard` path with a `"` or a line break is a failure.
- `connect::run(ctx, args) -> i32`: finds the server by name; refuses a `needs_you` server with its sentence without connecting, unless `--check`; checks the key file (exists, a file, no bits for group or others) and `ssh -V` (OpenSSH, 8.5 or newer); starts `ssh` in its own process group with the caller's stdin and stdout; passes stderr on; watches the list every 15 seconds; keeps the time limit; reports `servers.result`; answers the exit code.
- `connect::outcome(exit: i32, stderr_tail: &str) -> (outcome, detail)`, pure: the lines of the spec's "Facts".
- `askpass::run(prompt) -> i32`: `servers.secret`, the secret and a line end to stdout, 1 and nothing on any failure. Chosen in `lib.rs` when `SWITCHYARD_ASKPASS` is set and there is exactly one argument.
- `servers::host_key(id, attempt, asked, key_type, key)`: reports and prints `lines`; prints nothing and ends with 0 when Core cannot be asked. `NONE` for type and key (the `ORDER` call) is sent as absent.

- [ ] **Step 1:** Tests:
  - `the_command_is_the_one_of_the_contract`: one case for each `auth`, with and without port and user, with and without a terminal; the address is the last argument before the command and follows `--`.
  - `nothing_of_a_server_becomes_an_option`: a server as a hostile Core could answer it (address `-oProxyCommand=x`, user `-x`, key file `-F/x`) is refused, not passed.
  - `a_secret_is_in_no_argument_and_no_variable`: the stand-in `ssh` writes down both; the test's password is in neither.
  - `the_helper_answers_only_through_core`: with `SWITCHYARD_ASKPASS` and one argument it asks `servers.secret` with that prompt; a refusal prints nothing and ends with 1; with two arguments, or without the variable, `yard` is its usual self.
  - `a_yes_no_question_is_answered_no`: the helper writes `no` and asks Core nothing.
  - `both_helpers_get_the_same_attempt`: 32 lower-case hex digits, new for each connect; `servers.host_key` and `servers.secret` carry it.
  - `the_host_key_helper_reports_and_prints`: the offered key reaches Core; the answer's lines are printed; `NONE` is not sent as a key.
  - `exit_codes_come_through`: 0, 7 and 254 of the stand-in; 255 with a `yard connect:` line when it did not run.
  - `how_a_login_ended_is_told_apart`: a table from the recorded lines to `refused`, `host_key`, `unreachable` with its three details, `failed`; a host key failure shows `yard`'s one line and not the warning of `ssh`.
  - `a_key_file_that_is_missing_or_open_starts_no_ssh`, with the two sentences.
  - `an_old_or_missing_ssh_is_said`: `OpenSSH_8.4p1`, a program that is not OpenSSH, none.
  - `a_server_that_needs_the_owner_is_not_tried`, and `--check` tries it.
  - `a_removed_or_changed_server_ends_the_connection`: the stand-in sleeps; the list loses the server, or its revision grows; `ssh` is ended and the code is 255. A Core that does not answer ends nothing.
  - `the_time_limit_ends_ssh`: `--timeout 1`; 0 never; with a terminal there is none.
  - `input_and_output_are_untouched`: 1 MB of random bytes through stdin and stdout of the stand-in arrive the same.
  - `an_unknown_name_lists_the_names`; names are found without regard to case.
  - `an_older_runner_is_said`: -32601 becomes "Update Switchyard on this computer to use servers."
- [ ] **Step 2:** `cargo test -p switchyard-yard --test connect`: fails to compile.
- [ ] **Step 3:** Implement. On Linux the child gets `PR_SET_PDEATHSIG`; everywhere SIGTERM, SIGINT and SIGHUP of `yard` are passed on.
- [ ] **Step 4:** `cargo test -p switchyard-yard` passes.
- [ ] **Step 5:** Commit `feat(yard): connect an agent to its servers by name`.

### Task 4: `yard` and RDP

**Files:** `crates/yard/src/{rdp,rdp_open}.rs`; create `crates/yard/tests/rdp.rs`, `crates/yard/tests/fixtures/fake-freerdp.sh`.

**Produces:**
- `rdp::certificate(address: &str, port: u16, limit: Duration) -> Result<Vec<u8>, RdpError>`: the X.224 connection request that asks for TLS, then the start of a TLS 1.2 handshake, written by hand, that reads the certificate (DER) the server shows unencrypted, and closes. No TLS library: the Runner holds `yard` and builds without a C compiler. This reads the certificate and does not prove that the server owns it; FreeRDP proves that, with `/cert:fingerprint`, before any login. A server that speaks only TLS 1.3 gives `Failed` with a sentence. Every length read from the server is checked and the whole answer is limited to 64 KB. `RdpError { Unreachable(detail), NotRdp, Failed(String) }`.
- `rdp::check(ctx, server: &Server) -> i32`: reads the certificate, reports it (`servers.host_key`, type `x509`), stops when the answer's line is not that certificate; then, with a FreeRDP and `auth: password`, the login (`/auth-only`); prints the sentence of the spec; reports `servers.result`.
- `rdp_open::programs(path: &[PathBuf], system: System) -> Option<Found>`, pure over a list of folders; `Found { kind: FreeRdp2 | FreeRdp3 | WindowsApp | Krdc | Connections | Remmina, path }`; FreeRDP first, then the desktop's own.
- `rdp_open::freerdp_command(found, server, fingerprint_hex) -> (Vec<String>, StdinPlan)`, pure: address, user and the accepted certificate as arguments; the password only in what is written to stdin.
- `rdp_open::open(ctx, session, id) -> i32`: the certificate check first; then the program. For the desktop's own programs: the address and user as a link or a temporary `.rdp` file in a folder of mode 0700, removed after 60 seconds, holding no password.

- [ ] **Step 1:** Tests, against a small RDP stand-in in the test (a listener that answers the request and speaks TLS with a certificate made in the test):
  - `the_certificate_of_a_server_is_read_without_a_login`; `a_port_that_is_not_rdp_is_said`; `nothing_listening_and_silence_are_unreachable`.
  - `a_new_or_changed_certificate_stops_before_the_program`: the stand-in FreeRDP is never started.
  - `the_password_goes_to_stdin_only`: the stand-in records arguments, environment and stdin.
  - `only_the_accepted_certificate_is_given_to_freerdp`.
  - `freerdp_wins_and_the_desktops_own_is_next`: a table over folders with and without each program, for the three systems; none gives the sentence with the install command.
  - `the_rdp_file_holds_no_password_and_goes_away`.
  - `a_refused_login_is_reported_and_nothing_else_is`: the stand-in's exit codes for a wrong password, a locked account, success.
  - `a_command_after_the_dashes_is_refused_for_rdp`, with the sentence.
  - `without_freerdp_the_login_is_not_tried_and_the_code_is_0`.
- [ ] **Step 2:** `cargo test -p switchyard-yard --test rdp`: fails to compile.
- [ ] **Step 3:** Implement. The FreeRDP arguments and exit codes are **not verified** in the spec: take them from Task 12's first run on the Windows machine and write them into the spec's "Facts" before this task is called done.
- [ ] **Step 4:** `cargo test -p switchyard-yard` passes.
- [ ] **Step 5:** Commit `feat(yard): check and open an RDP server`.

### Task 5: The Runner passes it on

**Files:** `crates/runner/src/{ops,server}.rs`, `docs/remote.md`; test `crates/runner/tests/servers.rs`.

**Produces:** the four methods relayed from `agent.sock` like `creds.aws`; `Op::ServerCheck { session_id, name }`: starts the Runner's own program as `yard connect NAME --check` with `SWITCHYARD_SOCKET` (the agent socket), `SWITCHYARD_SESSION_ID` and the `PATH` a launch there gets, waits at most 30 seconds, answers its exit code. For Core's own computer the same code runs in-process, with Core's socket.

- [ ] **Step 1:** Tests: `the_four_server_calls_reach_core_and_no_other_does` (`servers.save`, `servers.accept_key`, `servers.try`, `servers.open`, `servers.remove` are -32601 at `agent.sock`); `a_secret_passes_through_and_is_in_no_log_of_the_runner`; `a_check_runs_yard_for_that_session_and_answers_its_code`; `a_check_ends_after_its_time`; `a_name_that_is_not_a_plain_name_starts_nothing`; `without_a_core_link_the_calls_fail_at_once`.
- [ ] **Step 2:** `cargo test -p switchyard-runner --test servers`: fails. **Step 3:** Implement; add the methods and the op to `docs/remote.md` ("Who may call what", the table of ops). **Step 4:** `cargo test -p switchyard-runner` passes.
- [ ] **Step 5:** Commit `feat(runner): let agents of a host reach their servers`.

### Task 6: Core: the list, the keys and the secrets

**Files:** `crates/core/src/engine/servers/{book,keys,secret}.rs`; create test `crates/core/tests/servers_book.rs`.

**Consumes:** Tasks 1 and 2.
**Produces:**
- `Engine::servers_list(&self, session_id) -> Result<Servers, RpcError>`, `servers_save(p)`, `servers_remove(p)`, `servers_accept_key(p)`.
- `Engine::servers_host_key(p) -> {lines}` and `keys::fingerprint(key_type: &str, key: &[u8]) -> String` (both forms of the contract).
- `Engine::servers_secret(p) -> {secret}` and `secret::expected(server: &Server, prompt: &str) -> bool`, pure.
- `Engine::servers_result(p)`, with Core's sentences for each problem, and the notice.
- `Engine::server_changed(&self, session_id)`: the event, at most once a second for a session.

- [ ] **Step 1:** Tests, with a stand-in key store:
  - `a_server_is_added_changed_renamed_and_removed`; the order stays; the 21st is refused.
  - `two_names_that_differ_in_case_are_one`, refused with `data: {field: "name"}`; another session may use the name.
  - `a_secret_is_stored_replaced_forgotten_and_never_answered_by_the_list`; a key store that fails saves nothing.
  - `changing_auth_drops_the_secret`; `changing_the_address_or_port_forgets_the_key`; a new name keeps both.
  - `the_offered_key_is_shown_and_only_that_one_is_accepted`: another fingerprint is -32005.
  - `a_changed_key_needs_the_owner_and_the_old_one_stays_named`; the old key offered again ends it.
  - `the_fingerprint_is_the_one_ssh_shows`: the key of the spec's "Facts" gives `SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0`; an `x509` one is hex pairs.
  - `a_secret_needs_a_running_agent_an_accepted_key_and_the_right_question`: each one missing is -32004; a table of prompts (`u@h's password: `, `Password:`, `(u@h) Password: `, `Enter passphrase for key '/k': ` taken where they fit; `Verification code:`, `Are you sure you want to continue connecting (yes/no)?`, a passphrase prompt for a password server, an empty one refused).
  - `a_secret_needs_the_accepted_key_in_the_same_attempt`: no key, another attempt's key or a key that is not the accepted one: -32004.
  - `an_attempt_gets_the_secret_once`.
  - `an_attempt_grows_old`: after 60 seconds -32004.
  - `after_a_refusal_nobody_gets_the_secret_until_the_owner_acts`: ten `servers.secret` after one `refused` answer ten times -32004; a new secret, or `servers.try`, ends it.
  - `a_key_without_its_passphrase_says_so`: asked without a stored one, then `refused`: the kind is `passphrase`.
  - `unreachable_keeps_nothing_back`; `ok_makes_it_ready_and_clears_the_problem`; `a_result_of_an_older_revision_is_ignored`.
  - `the_owner_is_told_once_for_a_server_and_a_reason`, and again after it worked.
  - `a_host_asks_only_about_its_own_sessions`: over host A's link, a session of host B and one of Core's computer are -32001; `servers.save` and `servers.accept_key` are -32601 there.
  - `the_secret_is_in_no_log_event_or_notice`: the log of the whole test file is searched for the test's passwords.
  - `a_finished_agents_list_is_shown_and_cannot_be_changed`.
- [ ] **Step 2:** `cargo test -p switchyard-core --test servers_book`: fails, the stubs refuse.
- [ ] **Step 3:** Implement. Key store calls run under `super::blocking` with `secret_timeout`.
- [ ] **Step 4:** Passes, and so do `--test remote` and `--test credential_values`.
- [ ] **Step 5:** Commit `feat(core): keep servers, their keys and their passwords for an agent`.

### Task 7: Core: the try, the life of an agent, what agents are told

**Files:** `crates/core/src/engine/servers/{check,life,told}.rs`; modify `crates/core/src/engine/{taught,sessions,remove}.rs` and the start of the loops in `engine/mod.rs`; create test `crates/core/tests/servers_life.rs`.

**Consumes:** Tasks 1, 2; `Workspace::server_check` by its signature; `server_changed` of Task 6 by its signature.
**Produces:**
- `Engine::servers_try(p) -> Servers`: the refusals of the contract; clears `refused`; one try for a server at a time; answers the list after the check.
- `Engine::servers_open(p) -> {argv}` and `Servers.rdp_program`, found on the `PATH` agents get, kept for a minute.
- `Engine::servers_usable(&self, session: &Session) -> (bool, Option<String>)`: the session's state, the host's link and `runner_is_new_enough(host, SERVERS_BROUGHT_IN)`.
- `Engine::servers_of_done(&self, session_id)`: deletes the secrets; called where a session becomes `done`. `Engine::servers_forget(&self, session_id)`: rows and secrets; called from `forget_session`. `Engine::servers_sweep(&self)` at start: leftovers, then rows and entries of sessions that are gone.
- `Taught.servers: bool` and `told::servers_text(yard) -> String`, the text of the spec with the `yard` of the agent's computer.

- [ ] **Step 1:** Tests:
  - `a_try_runs_the_check_where_the_agent_runs`: on Core's computer and, with the stand-in link, on a host; the answer holds what the check reported.
  - `a_try_needs_a_running_agent_a_connected_host_and_a_runner_that_knows_it`: the three refusals with their sentences.
  - `a_try_lets_a_refused_server_be_tried_once`; two tries of one server at once: the second is -32005.
  - `open_answers_yards_command_only_for_rdp`; without a program -32005 with the sentence.
  - `finishing_deletes_the_passwords_and_keeps_the_list`; `discarding` too.
  - `removing_deletes_everything`; `forgetting_a_host_with_its_agents` too.
  - `continue_and_retry_keep_everything`; `start_over` too.
  - `an_agent_opened_by_an_agent_has_no_servers`.
  - `a_key_store_that_fails_at_removal_is_tried_again_at_the_next_start`.
  - `a_start_clears_what_belongs_to_no_session`.
  - `every_agent_is_told_of_servers_and_of_no_name`: the text is in the instructions of a Claude Code and a Codex start; it holds no server's name, address or user; an agent on a host with an older Runner is not told.
  - `the_text_says_that_a_servers_words_are_data`.
- [ ] **Step 2:** `cargo test -p switchyard-core --test servers_life`: fails. **Step 3:** Implement. **Step 4:** Passes, and so do `--test launch`, `--test plan`, `--test yumdrake` (they compare the told text) and `--test direct_remote`.
- [ ] **Step 5:** Commit `feat(core): try servers, and clear them when an agent ends`.

### Tasks 8, 9, 10: The three apps

Side by side, from `docs/api.md`, the fixture of Task 0 and the two sketches of the spec. Where words differ, the spec's win.

**Files.**
- **8 KDE:** create `apps/kde/src/models/servers.{h,cpp}`, `src/qml/{ServersTab,ServerRow,ServerForm}.qml`, `src/testing/fakeservers.cpp`, `tests/tst_servers.cpp`; modify `src/client/wire.{h,cpp}`, `src/qml/AgentPage.qml` (one entry), `src/CMakeLists.txt`, `tests/CMakeLists.txt`, the place where `app.tunnels` is made, `tests/tst_qml.cpp`.
- **9 GNOME:** create `apps/gnome/core/src/servers.rs`, `core/src/testing/fake_servers.rs`, `app/src/{servers_tab,server_form}.rs`, `app/src/servers_tests.rs`; modify `core/src/{api_types,panel,lib}.rs`, `core/src/testing/mod.rs`, `app/src/{agent,main}.rs`.
- **10 macOS:** create `apps/macos/Sources/SwitchyardKit/{Servers,ServerModels}.swift`, `Sources/Switchyard/{ServersTab,ServerForm}.swift`, `Sources/FakeCoreKit/FakeServers.swift`, `Tests/SwitchyardKitTests/ServersTests.swift`; modify `Sources/SwitchyardKit/AppStore.swift` (the panel and the model), `Sources/Switchyard/AgentPanel.swift`, `Sources/FakeCoreKit/FakeCoreServer.swift`.

**What each shows:** the entry "Servers" in the strip; the list, the form, the key to accept and the buttons, as drawn.

- [ ] **Step 1:** Tests, the same cases in each app:
  - without the capability there is no entry; with it the entry is after "Environment";
  - the list shows name, protocol, user and address, the state in words, and `problem.text` as it is; a kind and a protocol the app does not know are shown by their words, without "Try" and "Open";
  - the form sends exactly the fields of `ServerInput`; an empty port and user are left out; the secret is sent only when typed, and the field is empty again after saving;
  - choosing "Key file" shows the path and passphrase and hides the password; "My own SSH setup" hides both; RDP offers "Password" and "The RDP program asks" and has "Empty: 3389";
  - a saved password shows "Saved" with "Replace" and "Forget", and the app holds no value to show;
  - for an agent on a host the key file has no "Choose…" and says "The file is on NAME, where this agent runs.";
  - a refusal of `servers.save` is shown beside the field it names and nothing closes;
  - an offered key shows its type and whole fingerprint, selectable; "Accept key" sends that fingerprint; a changed key shows the old and the new one and "Accept the new key";
  - "Save and try" saves, then tries; while a try runs the row says "Trying…" and its buttons wait;
  - "Open" is only on RDP rows; it runs the answer's `argv` and shows the line from stderr when the code is not 0; without `rdp_program` the row says "No RDP program was found. Install FreeRDP." and the button waits;
  - `usable: false` shows `note` and, for a finished agent, no buttons;
  - `servers_changed` for this agent reads the list again; for another agent nothing;
  - "Remove" asks once ("Remove db1? Its password is deleted.");
  - no password is in the app's log, its saved state or a tooltip;
  - a name of 40 letters, an IPv6 address, 20 servers and the narrowest panel cut nothing off; every control has a name for a screen reader and works by keyboard.
- [ ] **Step 2:** They fail. **Step 3:** Implement with the form parts, rows and buttons that exist. **Step 4:** The app's whole suite passes in its container; macOS on the runner.
- [ ] **Step 5:** Take pictures of the list and the form, light and dark, with invented servers (`db1.example`, `192.0.2.17`). Commit `feat(kde|gnome|macos): give an agent its servers`.

### Task 11: A real sshd in a container, for every day

**Files:** create `scripts/servers-real.sh`, `scripts/servers-real/{Dockerfile,server-start.sh,core-start.sh,secret-tool}`, `.github/workflows/servers.yml` (nightly and by hand).

**Behaviour:** three containers on a network of their own without a way out: a server (sshd from a pinned image; a user with a password, one with a key, one with a key that has a passphrase; a second host key to swap in), Core with a data folder, home and socket of its own, and an "agent" that is a shell with `SWITCHYARD_SESSION_ID`. The key store is a small program named `secret-tool` on Core's `PATH` that keeps values in a folder in memory. Passwords and keys are made for the run. `--help` says what it does; everything it made is removed, also after a failure.

- [ ] **Step 1:** Write the script with its asserts:
  - a new server: the try shows the fingerprint that `ssh-keygen -lf` prints on the server; before it is accepted, sshd's log shows no login attempt;
  - after accepting: `yard connect pw -- 'echo ok; exit 7'` prints `ok` and ends with 7, by password, by key and by key with passphrase;
  - the password is in no `/proc/*/cmdline` and `/proc/*/environ` of the agent's container while a command runs (looked at 20 times), and in no file of Core's folder;
  - a wrong password: sshd's log shows one failed login after ten `yard connect`;
  - the host key is swapped: the next connect fails, sshd's log shows no login, and the list says `changed`;
  - a removed server ends `yard connect pw -- sleep 300` within 20 seconds;
  - 5 MB through `cat` in both directions are the same bytes;
  - `ProxyJump` through a second container, set in the agent's SSH configuration, works; the banner of the server is not printed. (Both are "not verified" in the spec: write the result into its "Facts".)
- [ ] **Step 2:** In wave 1 it runs up to the first assert that needs Core, and fails there. After wave 2 it passes three times in a row.
- [ ] **Step 3:** Commit `test: run an agent against a real sshd`.

### Task 12: Virtual machines for Windows and RDP

The coordinator sets this up, on the owner's computer; no other task starts a machine. It can run while the apps are built: it needs only `yard` and Core of this branch.

**Files:** create `scripts/servers-vms.sh`, `scripts/servers-vms/{linux-user-data.yaml,windows-autounattend.xml,rows.sh}`.

**Behaviour:**
- `up`: makes everything below one folder (`$SERVERS_VMS`, by default `~/.cache/switchyard-servers-vms`): the downloaded images with their checksums, the disks, a key pair, the passwords (made for the run, in a file of mode 0600 there), the pid files. Machines are plain QEMU with KVM and user-mode networking: no libvirt network, no bridge, no root. Each port is forwarded to `127.0.0.1` only.
  - **Linux** (a pinned cloud image): sshd with a password user and a key user; xrdp.
  - **Windows Server** (Microsoft's evaluation image, installed unattended): the OpenSSH server and RDP with NLA switched on.
- `run`: a Core of its own (folder, socket, home and key store stand-in inside the folder) and the rows: SSH by password and by key to Linux; SSH to Windows with `cmd` and with PowerShell; the RDP certificate of Windows and of xrdp read and accepted; the login check with FreeRDP against Windows (right password, wrong password, and that one wrong try does not repeat); "Open" with FreeRDP reaching the desktop (a picture is taken by QEMU and kept in the folder); xrdp without NLA giving the "not tried" sentence.
- `down`: ends the machines and removes the folder, images included (`--keep-images` keeps the downloads for the next run).
- `check`: proves that nothing is left, and fails otherwise: no process whose command line names the folder; the folder is gone; none of its ports listens; no known_hosts entry for the forwarded addresses (asked with `ssh-keygen -F '[127.0.0.1]:PORT'` for the ports the script uses, which are fixed in the script; the file itself is not opened by the script); no entry under `switchyard-server` in the real key store. It reads no secret and prints none.
- `--help` on every command. `down` and `check` work after a failed or half `up`.

- [ ] **Step 1:** Write `check` and `down` first, and prove them on an empty folder and on a folder with a stray process.
- [ ] **Step 2:** `up` for Linux, then the Linux rows. Then Windows.
- [ ] **Step 3:** Write what was found into the spec's "Facts": the FreeRDP arguments and exit codes for versions 2 and 3, the prompts of a Windows OpenSSH server, password login through `keyboard-interactive`. Tell Task 4 at once when an assumption of its tests is wrong.
- [ ] **Step 4:** `down`, then `check` is green. Commit `test: try servers against Linux and Windows machines`.

### Task 13: Guide and notes

**Files:** create `docs/servers.md`; modify `docs/design.md` (sections 3, 8, 9 and 16), `README.md`, and the notes of the release that carries this.

- [ ] `docs/servers.md`: adding a server; comparing a host key (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`) and a Windows certificate; key files and passphrases; Windows over OpenSSH and how to switch it on; RDP and which program takes the password; what an agent is told; what an agent could still do; servers on another computer and where the password is then.
- [ ] `design.md`: 9 gains "9.6 Servers"; 16 gains the row "A password leaks into a chat or log"; 8 says that the list is no limit.
- [ ] The release notes say, under "Before you update back": remove the servers first.
- [ ] Check each sentence against the merged code. Commit `docs: explain the servers of an agent`.

## Done when

- The tests above pass, with the whole Rust suite, the three app suites and `scripts/servers-real.sh` three times in a row.
- `scripts/servers-vms.sh run` passed once, and `down` and `check` after it are green.
- `grep -rn "StrictHostKeyChecking=\(no\|accept-new\|ask\)" crates scripts` finds nothing outside tests that assert its absence.
- The spec's "Not verified" list is empty or each entry says what was found.
- The review of the whole branch has no open important finding.
- The owner has seen the pictures of the panel, added a server of their own, accepted its key, and seen an agent run a command on it.
