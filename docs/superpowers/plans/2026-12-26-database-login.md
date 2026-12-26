# Read-only Database Login Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The owner adds a Postgres or MongoDB database beside an agent's servers; the agent runs `yard query NAME 'STATEMENT'` and gets rows, from one statement that cannot write, cut to the owner's limits, without being shown the password; a login that can write is refused.

**Architecture:** A database is a server with the protocol `postgres` or `mongodb`: the same list, methods, key store entries, attempt and revision rules. `yard` speaks both protocols itself, in Rust, where the agent runs: Postgres on `postgres-protocol`, MongoDB on `bson`, TLS on `rustls` with a provider that needs no C compiler, and "through a server" on the `ssh` of `yard connect` with `-W`. Core gains rules and fields, and no method. The three apps add one form and one kind of row.

**Tech stack:** Rust 1.94 (`postgres-protocol`, `bson`, `rustls`, `rustls-graviola` or what the trial chooses, `webpki-roots`, `hmac`, `sha1`, `sha2`, `pbkdf2`, `md-5`), OpenSSH 8.5 or newer, the `aws` CLI 2 (optional), Qt 6 / QML, GTK 4 / libadwaita, SwiftUI, Docker for the tests.

**Spec:** `docs/superpowers/specs/2026-12-26-database-login-design.md`, binding for every task; read "How it fits the servers' rules" twice. **Contract:** `docs/api.md`, "Servers", and the part "Databases" that Task 0 adds to it. **Base:** `feat/agent-servers` as merged into `main` (the servers release, 0.1.23). Nothing here starts before that merge.

As the owner asks of plans, this one has no full code: it gives files, signatures, behaviour, test names and what each test asserts.

## Global constraints

- A password, an AWS token or an AWS key is never in argv, an environment variable, a file, a log, a `Debug` output, an error text, a notice, an event or an answer other than that of `servers.secret`. `yard` holds them in a type that prints nothing and wipes on drop.
- No login is sent before the certificate is verified by the server's `tls.mode`. With `none`, only SCRAM is spoken; a database that asks for the password itself is refused.
- Two statements never run in one call. The agent's text is never put into a statement of ours, and never sent through Postgres' simple protocol.
- Core and the apps keep no statement and no result: not in a log, a row, an event or a notice. What a database prints reaches the agent's stdout and stderr only, never `servers.result.detail`, a problem text or a panel.
- An address, user, database name, profile or region is one argument or one field of a protocol message, or refused: never an option of `ssh` or `aws`, never part of a shell line or of SQL.
- An agent, and a host's link, can never add or change a database, accept a certificate or end a hold.
- No new RPC method, no change of the link protocol, no store migration, no new key store service. Every change of the API is additive.
- `yard` and everything it depends on builds for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` without a C compiler: `scripts/test-critical.sh` checks that for the Runner, and must stay green at every commit.
- No test uses a real database of the owner, an AWS account, `~/.aws`, `~/.ssh`, the owner's key store or running Core. Containers are on a Docker network without a way out; AWS is a stand-in `aws` program.
- Test first: write the named tests, see them fail for the expected reason, then implement.
- Rust: `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` are clean at each commit. Cargo tests run with `env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR"`.
- No version is bumped by a task; `DATABASES_BROUGHT_IN` is set by the coordinator to the release that carries this.
- Commits: conventional, say why, with the attribution lines.

## Review focus

Each is pinned by a test in the task named.

1. The password is found nowhere but in the key store stand-in and the bytes to the database: not in argv, environment, files, logs or any answer but one (Tasks 2, 7, 12).
2. With `public`, `ca` and `pinned`, a server with a wrong, changed or unverifiable certificate gets no login byte; with `none`, a database that wants the password in the clear gets none (Tasks 3, 4, 5, 12).
3. A login that can write runs no statement of the agent, and gets no password again until the owner acts (Tasks 2, 6, 7, 12).
4. Every row of the design's table "What makes it read only" with a login that may write: nothing is written (Tasks 3, 4, 12).
5. `'SELECT 1; DROP TABLE t'`, `COPY … TO PROGRAM`, `{"aggregate": …, "pipeline": [{"$out": …}]}`, `{"insert": …}`: refused, the first by the database inside a read-only transaction, the others before anything is sent (Tasks 3, 4, 12).
6. Ten tries with a wrong password are one login at the database (Tasks 2, 12).
7. A database of host A is never answered to a session of host B; a host's link cannot save one (Task 1; the existing scoping test gains a database).
8. A changed `tls`, user or `through` makes a running query's secret call fail by the revision (Tasks 1, 2).

## Shared files

Five features are built at the same time (launcher, calendar, database, otel, opencode). These files are theirs too, or the servers release's. This plan changes each in one task only, in the place named, and as little as said.

| File | Who changes it here | What, and how little |
|---|---|---|
| `docs/api.md` | Task 0 only | A part "Databases" at the end of "Servers"; one word in the row of `system.ping`. No other section. |
| `crates/proto/src/rpc.rs` | Task 0 | One constant, `CAPABILITY_DATABASES`, beside `CAPABILITY_SERVERS`. |
| `crates/proto/src/lib.rs` | Task 0 | One `mod` and one `pub use` line. |
| `crates/proto/src/servers.rs` | Task 0 | Optional fields on `Server`, `ServerInput`, `Servers`; a call into the new `databases.rs` from `validate()`. The rules themselves are in `crates/proto/src/databases.rs`. |
| `crates/core/src/call.rs` | Task 0 | Two optional fields: `ServersHostKeyParams.trust`, `ServersResultParams.access`. |
| `crates/core/src/dispatch.rs`, `crates/core/src/remote.rs`, `crates/core/src/api.rs` | nobody | Not touched: there is no new method. |
| `crates/core/src/engine/mod.rs` | Task 0 | One line: the capability in the answer of `system.ping`. |
| `crates/core/src/engine/taught.rs` | Task 2 | One field `databases: bool` in `Taught` and its two uses. The text is in `servers/told.rs`. |
| The key store (`crates/secrets`) | nobody | Not touched: the same service and account. |
| `crates/yard/src/commands.rs` | Task 0 | The command `Query` and its one line of dispatch. Nothing after. |
| `crates/yard/src/lib.rs` | Task 0 | One `pub mod query;`. |
| `crates/yard/src/connect.rs`, `crates/yard/src/servers.rs` | Task 0 (two stubs), then Task 7 | `forward_command`, the dispatch of a database, the state in the list. |
| `crates/yard/Cargo.toml`, `Cargo.lock` | Task 0, once, with what the trial chose | Every dependency of every task. No later task adds one; a task that needs another crate says so and waits. |
| `apps/kde/src/CMakeLists.txt` | Task 9 | The new QML file and nothing else. |
| Each app's wire types and stand-in Core for servers (`apps/kde/src/models/servers.*`, `apps/kde/src/testing/fakeservers.cpp`; `apps/gnome/core/src/servers.rs`, `.../testing/fake_servers.rs`; `apps/macos/Sources/SwitchyardKit/ServerModels.swift`, `.../FakeCoreKit/FakeServers.swift`) | Tasks 9, 10, 11, one app each | Optional fields; a database among the stand-in's servers. The general stand-ins (`fakeserver.cpp`, `FakeCoreServer.swift`) are not touched. |
| Each app's Servers tab and row | Tasks 9, 10, 11 | A second button, and a row's second line. The form is a new file. |
| Settings pages and their menus | nobody | Not touched: databases live in the agent's panel. |
| `.github/workflows/*` | Task 12 | One new file, `databases.yml`. No existing workflow changes. |
| `scripts/test-critical.sh`, `packaging/build-runner.sh` | nobody, unless the trial ends in the fallback (then Task 5) | See "If the trial fails". |
| `docs/servers.md` | Task 13 | One part "Databases", and rows in its two tables. |

## Order and models

| Wave | Tasks, side by side | Model |
|---|---|---|
| 0 | T The trial of TLS (4 hours, then it stops and says what it found); 0 The contract. Side by side: the contract is the same whatever the trial finds, only its `Cargo.toml` lines wait for the verdict. | Sonnet for both; Opus reviews 0 and reads the trial's verdict before wave 1 starts |
| 1 | 1 Core: what is saved; 2 Core: who gets the secret; 3 Postgres; 4 MongoDB; 5 TLS and the way there; 6 The check of the login; 7 The command; 8 AWS login; 9 KDE; 10 GNOME; 11 macOS (Kit, on Linux); 12 the container test (its part without Switchyard first) | Sonnet; Opus reviews 2 with care for who gets a secret, and 3 and 4 for what may run |
| 2 | 12 finished, green three times; 13 the guide; pictures of the three apps on Linux; the Mac run, **once, together with the other four features** (see Task 11) | Sonnet; Haiku for 13 |
| 3 | Review of the whole branch, then one round of fixes. Before the merge, offer the owner `/agentic-top10-review` on the diff: it gives agents a new tool. | Fable; Sonnet |

Every task has a worktree and a branch `database/tN-name` from `feat/database-login`, which only the coordinator merges into. Opus reviews each task as it is done: that its tests were written first, cover the behaviour and pass with the affected suite. No two tasks change the same file: Task 0 makes every shared file and every module with its stubs, and after it each file below belongs to one task. A task that finds it needs another's file says so and waits. A task that has failed twice goes one model up, with what was tried.

TypeSafe (`typesafe-ai`): each Sonnet task uses it for its red-phase check and for approach choices inside the task, Opus for scoring its reviews, Fable for the final verdict, and each handoff carries the scores. If its calls are not allowed or fail, the task says so and goes on.

## If the trial fails

The trial (Task T) ends with one of three verdicts, written into the design's "Facts".

- **A. `rustls-graviola` passes.** Task 0 adds it. Nothing else changes.
- **B. Only `rustls-rustcrypto` passes.** Task 0 adds that one, pinned to the exact pre-release. Task 5 is the same but for the provider's name. The final review reads its open issues.
- **C. Neither.** The fallback of the design: the same code, with `ring`, behind a build feature of `yard`.
  - Task 0: `crates/yard/Cargo.toml` gets a feature `tls` (on by default) that brings `rustls` with `ring`, `webpki-roots`; `crates/runner/Cargo.toml` takes `yard` with `default-features = false`. So `cargo build -p switchyard-runner --target …-musl` (as `packaging/build-runner.sh` and the check in `scripts/test-critical.sh` do) has no `cc`, and a build of the workspace has TLS.
  - Task 5: `query/tls.rs` is compiled with the feature; without it `tls::connect` answers `NoTls::Build`, which Task 7 reports as `no_tls` / `build`: "Switchyard on COMPUTER cannot speak TLS yet." `none` through a server works everywhere. Task 5 adds a line to `scripts/test-critical.sh` that builds `yard` without the feature, and checks in `packaging/` that the packages of this computer and the Mac build `yard` with it (they build the workspace; the task proves it with `yard query --help` printing whether TLS is built in).
  - Task 13 says in the guide that an agent on a host reaches only databases without TLS, through a server.
  - Nothing else moves. Approach C of the design (Core runs the query) is not built.

---

### Task T: The trial of TLS without a C compiler

**Model:** Sonnet. **Time:** 4 hours of work, then it stops, whatever is open. **Needs:** nothing. **Changes in the repository:** only the design's "Facts", "Not verified" and "Calls we made" (the verdict and what was measured). The trial's code is thrown away; it lives in the scratch folder, outside the tree.

**What it tries**, in this order, stopping at the first provider that passes everything:

1. A small program with `rustls` (the version in `Cargo.lock`, `default-features = false`, features `std`, `tls12`, `logging` off) and `rustls-graviola`: `cargo tree -e normal,build --target x86_64-unknown-linux-musl` has no line beginning `cc v`; it builds for both musl targets with `rust-lld` as `packaging/build-runner.sh` sets it; `cargo check` passes for `aarch64-apple-darwin` and `x86_64-apple-darwin`.
2. It completes a handshake, TLS 1.2 and TLS 1.3, and reads a row, with a Postgres container (after `SSLRequest`) and a MongoDB container, each with a certificate made for the run.
3. It verifies chains under roots of the three kinds Amazon uses: RSA 2048 with SHA-256, RSA 4096 with SHA-384, ECDSA P-384 with SHA-384 (made with `openssl` for the run; Amazon's real bundle is only parsed, all of it, and counted).
4. A wrong name, an unknown authority, an expired certificate: each fails before a byte of ours follows the handshake.
5. "This certificate only": a verifier of our own that takes exactly one certificate (DER) and still checks the handshake's signature with the provider's algorithms; a server with the same certificate text but another key fails.
6. An older processor: what the provider does without AVX2 (read its code; run under `qemu-x86_64 -cpu Nehalem` if `qemu-user` is installed). The verdict says how `yard` finds out beforehand (`is_x86_feature_detected!` for the list in the design) so that it answers a sentence.
7. The size of the program with and without TLS, and the licences of every new crate (MIT, Apache-2.0, ISC, BSD, Unicode, MIT-0 pass; anything else is named).
8. Beside TLS, fifteen minutes: with the sshd image of `scripts/servers-real`, `ssh -W HOST:PORT` with every option `connect::ssh_command` sets: does it forward, and does `LocalCommand` still run. The answer goes to Task 7.

If Graviola fails a point, the same list with `rustls-rustcrypto`. If both fail: verdict C, with the points that failed.

**Acceptance:** the design names the verdict (A, B or C), the provider's exact version, what each point showed, and what was not reached in the time. No dependency is added to the tree by this task.

- [ ] **Step 1:** Points 1 to 3 for Graviola. **Step 2:** Points 4 to 7. **Step 3:** Point 8. **Step 4:** The second provider, only if needed. **Step 5:** Write the verdict; commit `docs: say what the trial of TLS for databases found`.

---

### Task 0: The contract

**Model:** Sonnet; Opus reviews it before wave 1. **Needs:** the trial's verdict, for Step 4 only. Small: types, rules, stubs; no behaviour.

**Files:** create `crates/proto/src/databases.rs`, `crates/proto/tests/fixtures/databases.json`, `crates/core/src/engine/servers/database.rs` (stubs), `crates/yard/src/query/{mod,postgres,mongo,transport,tls,through,access,aws,output}.rs` (stubs); modify the files of "Shared files" that name Task 0, `crates/core/src/engine/servers/{mod,book}.rs` (the constant `DATABASES_BROUGHT_IN`; the new fields of `Stored` with defaults and their names in `TOP_FIELDS` and `SERVER_FIELDS`), `docs/api.md`.

**Produces:**
- Constants: `PROTOCOL_POSTGRES = "postgres"`, `PROTOCOL_MONGODB = "mongodb"`, `DATABASE_PROTOCOLS`; `AUTH_AWS_SSO = "aws_sso"`; `TLS_PUBLIC`, `TLS_CA`, `TLS_PINNED`, `TLS_NONE`; `TRUST_AUTHORITY = "authority"`, `TRUST_NONE = "none"`; `KEY_TYPE_X509_CA = "x509-ca"`; `PROBLEM_CAN_WRITE`, `PROBLEM_AWS_LOGIN`, `PROBLEM_NO_TLS`; `OUTCOME_AWS_LOGIN`, `OUTCOME_NO_TLS`; `DETAIL_CPU`, `DETAIL_BUILD`; `MAX_CA = 512 * 1024`; `MAX_SECONDS = 600`, `MAX_ROWS = 10_000`, `DEFAULT_SECONDS = 30`, `DEFAULT_ROWS = 500`; `MAX_HIDE = 50`; `CAPABILITY_DATABASES = "databases"`. `PROTOCOLS` stays `["ssh", "rdp"]`.
- Types, all with `#[serde(default, skip_serializing_if…)]` on what is optional, words as `String`:
  - `TlsInput { mode: String, ca: Option<String> }` (the PEM text); `Tls { mode: String, ca: Option<CaPrint> }`; `CaPrint { name: String, certificates: u32, sha256: String }`.
  - `AwsLogin { profile: String, region: String }`; `Limits { seconds: u32, rows: u32 }`; `Access { checked_at: DateTime<Utc>, reads_only: bool, findings: Vec<String> }`; `AccessReport { reads_only: bool, findings: Vec<String> }` (what `yard` sends).
  - `ServerInput` gains `database: Option<String>`, `tls: Option<TlsInput>`, `ca_name: Option<String>`, `through: Option<String>`, `aws: Option<AwsLogin>`, `limits: Option<Limits>`, `hide: Vec<String>`. `Server` gains `database`, `tls: Option<Tls>`, `through`, `aws`, `limits`, `hide`, `access: Option<Access>`. `Servers` gains `database_protocols: Vec<String>` and `database_howto: BTreeMap<String, String>` (both left out when empty).
- `databases::is_database(protocol: &str) -> bool`; `databases::default_port(protocol) -> Option<u16>` (5432, 27017).
- `databases::validate(input: &ServerInput) -> Result<(), FieldProblem>`, called by `ServerInput::validate` for a database protocol, with every rule that needs no stored state. New `field` words: `database`, `tls`, `through`, `aws`, `limits`, `hide`.
  - `auth`: `password` or `aws_sso`; `aws_sso` only with `postgres`. `key_file` never.
  - `user`: required; the rules of `user_ok` for `ssh`.
  - `database`: 1 to 63 of letters, digits, `_`, `-`, `.`, `$`; not beginning with `-`; for `postgres` left out means the user's name, for `mongodb` required.
  - `tls`: required; `mode` one of the four; `ca` only with `ca`, at most `MAX_CA`, and `pem_certificates` finds at least one; `none` only with `through`, and never with `aws_sso`.
  - `aws`: required with `aws_sso` and refused otherwise; `profile` 1 to 64 of letters, digits, `_`, `-`, `.`; `region` as `eu-west-1` (lower-case letters, digits, `-`, at most 32); neither begins with `-`.
  - `limits`: `seconds` 1 to `MAX_SECONDS`, `rows` 1 to `MAX_ROWS`; left out means the defaults.
  - `hide`: at most `MAX_HIDE` patterns of 1 to 64 letters, digits, `_`, `-`, `.`, and `*`.
  - `through`: a plain id; `ssh` and `rdp` servers refuse every database field.
- `databases::pem_certificates(text: &str) -> Result<Vec<Vec<u8>>, &'static str>`: the DER of every `CERTIFICATE` block; other blocks are refused (a private key pasted by mistake must not be stored). No X.509 parsing.
- `databases::hides(patterns: &[String], column: &str) -> bool`: case ignored, `*` is any run of characters.
- `ServersHostKeyParams.trust: Option<String>`; `ServersResultParams.access: Option<AccessReport>`.
- `docs/api.md`, "Databases": the fields; the rules above; `tls` and how `servers.host_key` answers CA lines and takes `trust`; the prompts `postgres` and `mongodb`; `access` and `can_write`; which changes grow the revision; the outcomes `aws_login` and `no_tls`; `yard query` with its options, output and exit codes, and that `yard connect NAME --check` is the try; the compatibility paragraph (capability, an older app, an older Runner, an older Core that reads a database row). Written from the design; where the two differ the design wins and the task says so.
- Stubs with the signatures of Tasks 1 to 8, each answering "not built", so that every later task compiles alone: `connect::forward_command`, `query::run`, and one public function per `query/*.rs` as its task names it below. Until wave 1 is merged, `Servers.database_protocols` is empty, so no app offers a database.
- `crates/yard/Cargo.toml` and `Cargo.lock`: every crate of the tech stack, with the provider of the trial's verdict.

- [ ] **Step 1:** Tests in `crates/proto/src/databases.rs` and `servers.rs`:
  - `a_database_reads_as_the_fixture`: a Postgres with `ca`, `through` and `access`; a MongoDB with `pinned` and findings; one with `aws_sso`; nothing is lost or added on the way back.
  - `an_older_list_reads_without_the_new_fields`: `fixtures/servers.json` still reads, and writes back unchanged (no empty `hide`, no `null`).
  - `a_database_needs_its_fields`: a table of refusals with the `field` each names: no `tls`, no user, `mongodb` without `database`, `aws_sso` with `mongodb`, `aws_sso` without `aws`, `none` without `through`, `none` with `aws_sso`, `ca` without a certificate in it, a CA with a `PRIVATE KEY` block, a CA of `MAX_CA + 1` bytes, `key_file` on a database, 601 seconds, 0 rows, 51 patterns.
  - `nothing_of_a_database_becomes_an_option`: database `-x`, profile `--endpoint-url=x`, region `-r`, pattern with a quote: refused.
  - `a_server_takes_no_database_field`: `ssh` with `tls`, `rdp` with `limits`: refused.
  - `pem_certificates_are_found_and_counted` (one, three, with text between; none; a broken base64).
  - `a_pattern_hides_by_name`: `email`, `*name*`, `E*`, case ignored; `e` does not hide `email`.
- [ ] **Step 2:** They fail to compile: the names are missing.
- [ ] **Step 3:** Implement the types and rules; write the part of `docs/api.md`; add the stubs.
- [ ] **Step 4:** Add the dependencies by the trial's verdict; `cargo tree --locked -p switchyard-runner -e normal,build --target x86_64-unknown-linux-musl --prefix none | grep '^cc v'` finds nothing.
- [ ] **Step 5:** `cargo test -p switchyard-proto`, `cargo check --workspace --all-targets`, `cargo test -p switchyard-core --test servers_book --test servers_life --test remote`, `cargo test -p yard` and `scripts/test-critical.sh` pass.
- [ ] **Step 6:** Commit `feat(proto): describe a database among an agent's servers`.

**Acceptance:** every later task compiles against it alone; an app and a `yard` of the servers release work unchanged against this Core.

---

### Task 1: Core: what is saved

**Model:** Sonnet. **Needs:** Task 0. **Files:** `crates/core/src/engine/servers/{book,database}.rs`; test `crates/core/tests/servers_databases.rs` (create; Task 2 has a file of its own).

**Produces:**
- `database.rs`: `pub(super) fn save_problem(input: &ServerInput, rows: &[Row], old: Option<&Stored>) -> Option<RpcError>`: the rules that need the list. `through` names an `ssh` server of this session, not itself (`field: "through"`, "Choose an SSH server of this agent."); a database with `ca` needs a text now or a stored one.
- `database.rs`: `pub(super) fn ca_of(text: &str, name: Option<&str>) -> Result<(Vec<String>, CaPrint), RpcError>`: the certificates in base64 and their print (`sha256` over the DER of all, in order).
- `database.rs`: `pub(crate) fn howto() -> BTreeMap<String, String>`: the two texts to copy, with `LOGIN` and `DATABASE` as the words to replace; the Postgres one has the `REVOKE` for PostgreSQL 14 and older.
- `Stored` (fields made by Task 0): `ca: Vec<String>` beside `accepted`, not inside `server`.
- `book.rs`, `servers_list`: `database_protocols` (`DATABASE_PROTOCOLS` when the session's Runner is new enough by `DATABASES_BROUGHT_IN`, else empty) and `database_howto`.
- `book.rs`, `save_server`: calls `save_problem`; stores the CA. An `aws_sso` login takes no secret (-32602, as `own` today) and drops a stored one.
- `book.rs`, `changed_server`: `revised` also when `database`, `tls.mode`, the CA's `sha256`, `through` or `aws` differ; then `access` is `None`. A changed `tls.mode` or CA is `moved`. `limits`, `hide` and the name revise nothing. A database that an app saved without `limits` gets the defaults.
- `book.rs`, `servers_remove`: -32005 "NAME goes through this server. Change or remove NAME first." while a database names it in `through`; `save_server` refuses to turn such a server into `rdp` the same way.
- A session of a Runner older than `DATABASES_BROUGHT_IN`: saving a database is -32005 "Update Switchyard on COMPUTER to use databases."

- [ ] **Step 1:** Tests, with the engine and stand-in key store of `servers_book.rs`:
  - `a_database_is_saved_and_listed_with_its_fields`; the list holds the CA's print and not its text, anywhere in the answer.
  - `the_ca_stays_when_a_change_sends_none`, and `another_ca_forgets_the_accepted_certificate_and_grows_the_revision`.
  - `what_changes_the_login_grows_the_revision_and_forgets_access`: a table over `database`, `tls.mode`, `through`, `aws`, user, secret (grow) and `limits`, `hide`, name (do not).
  - `a_cleared_field_stays_cleared`: `through` set, then saved without it, then read again from the store: absent. (This fails if the field is missing from `SERVER_FIELDS`.)
  - `a_field_of_a_newer_version_is_still_kept` beside the new ones.
  - `through_names_an_ssh_server_of_the_same_agent`: an RDP server, a database, itself, a server of another session, an unknown id: refused with `field: "through"`.
  - `a_server_on_the_way_is_not_removed_or_turned_into_rdp`.
  - `an_aws_login_keeps_no_secret`: a secret with `aws_sso` is refused; a change from `password` deletes the entry and notes the leftover as a server's does.
  - `a_database_shares_names_and_the_limit_of_twenty`.
  - `an_older_runner_gets_no_database`: `database_protocols` is empty for its session, and a save is refused with the sentence.
  - `a_change_from_an_app_that_knows_no_databases_is_refused`: the stored database, saved back with only the old fields: -32602 with `field: "tls"`, and the row is as before.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p switchyard-core --test servers_databases --test servers_book --test servers_life` passes.
- [ ] **Step 5:** Commit `feat(core): keep a database among an agent's servers`.

**Acceptance:** the tests; `servers_book` unchanged and green.

---

### Task 2: Core: who gets the secret, and what a check says

**Model:** Sonnet; Opus reviews with care for who gets a secret. **Needs:** Task 0 (the fields of `Stored`). **Files:** `crates/core/src/engine/servers/{keys,secret,check,life,told}.rs`, `crates/core/src/engine/taught.rs`; test `crates/core/tests/servers_database_secret.rs` (create).

**Produces:**
- `keys.rs`, `servers_host_key`:
  - without a key, for a database with `ca`: `lines` are `ASKED x509-ca BASE64`, one for each stored certificate; with `pinned` the accepted certificate as today; with `public` and `none` none.
  - with a key and `trust: "authority"`, only when the server is a database with `public` or `ca` (-32602 otherwise): the key becomes the accepted one of this attempt without the owner; `host_key.state` is `accepted`, `host_key.accepted` its print; never `offered` or `changed`; `servers_changed` only when the print is another.
  - with `trust: "none"` and no key, only for a database with `none`: the attempt counts as having shown the key (stored as the key type `none`); `host_key.accepted` stays absent.
  - a database with `pinned`: as RDP today, `trust` refused.
- `secret.rs`, `expected`: `(postgres, password)` and `(mongodb, password)` take exactly the protocol's name as the prompt.
- `secret.rs`, `closed`: also "This login can write." while `server.access` says `reads_only: false`.
- `secret.rs`, `servers_result`: stores `access` (with Core's time as `checked_at`) from an `ok` of an attempt that is believed by today's rules. `reads_only: false` makes the server `needs_you` with `can_write`, "This login can write: FINDINGS. Use a login that can only read." (findings joined, at most 300 characters, each at most 120 plain characters, at most 20; they are `yard`'s words, never the database's), voids open attempts as a refusal does, and tells the owner by `server_needs_you` when it was the agent's own connection. `aws_login`: state `unreachable`, kind `aws_login`, "The AWS login of PROFILE has expired. Run `aws sso login --profile PROFILE` on COMPUTER."; detail `profile`: "PROFILE is not an SSO profile."; it never holds anything back. `no_tls`: `unreachable`, kind `no_tls`, the sentence by `detail` (`cpu`, `build`). `refused` of a database: "The database refused the login."
- `check.rs`, `servers_try`: clears `access` together with the refusal, for a database; -32005 "Update Switchyard on COMPUTER to use databases." for an older Runner. Nothing else: the Runner's try is `yard connect NAME --check` already.
- `life.rs`: a finished agent's database loses `access` with its password.
- `told.rs`: `pub(crate) fn databases_text(yard: &str) -> String`, the sentence of the design; `taught.rs`: `Taught.databases`, true when the Runner is new enough by `DATABASES_BROUGHT_IN`, appended after the servers' text.

- [ ] **Step 1:** Tests:
  - `a_ca_database_gives_the_secret_after_a_verified_certificate`: `host_key` without a key answers the CA lines; then with `trust: authority`; then `servers.secret` with the prompt `postgres` answers.
  - `without_the_trust_call_nothing_is_given`, for `ca`, `public` and `none`.
  - `trust_is_refused_where_the_owner_pins`: a `pinned` database, an SSH server and an RDP server with `trust`: -32602, and the server is unchanged.
  - `a_pinned_database_is_an_rdp_certificate`: new, accepted, changed, as `servers_book` tests RDP.
  - `another_certificate_under_the_same_authority_needs_nobody`: the print changes, the state stays `accepted`, one event.
  - `the_prompt_is_the_protocol`: `rdp` or `password:` for a Postgres is "This question is not answered."
  - `once_for_an_attempt_and_only_for_the_same_revision`, for a database.
  - `a_login_that_can_write_is_held_back`: `ok` with `access.reads_only: false` → `needs_you`, `can_write`, one notice; the next `servers.secret` is -32004; `servers.try` clears it; an `ok` with `reads_only: true` then makes it `ready` with `access.checked_at`.
  - `access_is_believed_only_from_an_attempt_that_logged_in`: a result with `access` from an attempt without the key, or without the secret: nothing changes.
  - `findings_are_cut_and_plain`: 30 findings with control characters → 20, plain, the sentence within 300.
  - `a_refused_database_login_is_one_hold`, and ten more attempts get no secret.
  - `an_expired_aws_login_holds_nothing_back`; `no_tls_says_why`.
  - `agents_are_told_of_databases_only_where_yard_can`: local yes; a host with an older Runner no.
  - `a_database_of_another_host_is_not_found`: the three methods over a link, for a session of another host: -32001.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p switchyard-core --test servers_database_secret --test servers_book --test servers_life --test remote` passes.
- [ ] **Step 5:** Commit `feat(core): give a database's password to a verified connection only`.

**Acceptance:** the tests; every existing servers test unchanged and green.

---

### Task 3: `yard`: Postgres

**Model:** Sonnet; Opus reviews what may run. **Needs:** Task 0. **Files:** `crates/yard/src/query/postgres.rs`; create `crates/yard/tests/query_postgres.rs` and `crates/yard/tests/support/pg_script.rs` (a scripted server on a socket pair).

**Produces** (over any `Read + Write`; no socket, no TLS and no Core in this file):
- `pub trait Stream: Read + Write + Send {}` is in `transport.rs` (Task 0's stub). `pub type AskSecret<'a> = &'a mut dyn FnMut() -> Result<Secret, Failed>` (called at most once, and only when the database asks).
- `pub fn start(stream: Box<dyn Stream>, login: &Login, ask: AskSecret, verified_tls: bool, limits: &Limits) -> Result<Session, Failed>`; `Login { user, database }`. Startup with `default_transaction_read_only=on`, `statement_timeout` in milliseconds, `application_name=switchyard`, `client_encoding=UTF8`. SCRAM-SHA-256 with `postgres_protocol::authentication::sasl` (without channel binding); MD5 and a clear password only with `verified_tls`; else `Failed::WantsClearPassword`. `AuthenticationOk` without a question never calls `ask`. Any other request (GSS, SSPI) is `Failed::Unsupported`.
- `pub fn read_only(session: &mut Session, statement: &str, rows: u32, sink: &mut dyn RowSink) -> Result<Ended, Failed>`: simple protocol for our own `BEGIN READ ONLY` and `SELECT 1` only; then `Parse` (unnamed, no types), `Bind` (no values, text results), `Describe`, `Execute` with `rows` as the most, `Sync`; then `ROLLBACK` and `Terminate`. `Ended { more: bool }` (`PortalSuspended`). A `CopyInResponse`, `CopyOutResponse` or `CopyBothResponse` ends the connection with `Failed::Copy`. Notices are dropped.
- `pub fn fixed(session: &mut Session, statement: &'static str) -> Result<Vec<Vec<Option<String>>>, Failed>`: for the check of Task 6, inside the same read-only transaction, before the agent's text. `&'static str`, so that no text of an agent can reach it.
- `pub fn cancel(target: &CancelKey, connect: &dyn Fn() -> Result<Box<dyn Stream>, Failed>)`: a `CancelRequest` on a second connection, when the time is over.
- `pub trait RowSink { fn columns(&mut self, names: &[String]); fn row(&mut self, values: &[Option<&[u8]>]) -> Go; }` (`Go::Stop` when the size is reached), also in Task 0's stub, shared with Task 4.
- `Failed`: `Refused` (28P01, 28000), `Database { code, message }` (the statement's own error; the only place a database's text is kept), `WantsClearPassword`, `Unsupported(&'static str)`, `Copy`, `Timeout`, `Closed`, `Protocol`. Every length read from the server is checked; one message is at most 64 MB, and what is over the size limit is read and dropped, not kept.

- `pub fn reads(statement: &str) -> Result<(), Refusal>`, pure: the first word, after white space, `--` and nested `/* */` comments and `(`, is `SELECT`, `WITH`, `VALUES`, `TABLE`, `SHOW` or `EXPLAIN`, case ignored; else refused by name (the design's correction). `read_only` calls it itself before a byte is sent, so no caller can forget it. Tests: `only_reading_words_pass` (`DO`, `COPY`, `LOCK`, `ANALYZE`, `CALL`, `SET`, `COMMIT`, `VACUUM`, `NOTIFY`, an empty text, an unclosed comment: refused with nothing sent), `a_word_behind_comments_is_found`.

- [ ] **Step 1:** Tests against the scripted server (recorded message by message from PostgreSQL's protocol description):
  - `scram_logs_in_and_never_sends_the_password`: the bytes sent hold neither the password nor its MD5.
  - `a_clear_password_is_sent_only_inside_verified_tls`; `md5_likewise`; without TLS both end with `WantsClearPassword` and nothing sent.
  - `a_database_that_asks_nothing_is_never_asked_for_the_secret`.
  - `a_wrong_password_is_refused_once`: `Refused`, one attempt, the secret wiped.
  - `the_agents_text_goes_through_parse_only`: the script sees `Q "BEGIN READ ONLY"`, `Q "SELECT 1"`, then `P` with exactly the text, and no `Q` with it.
  - `rows_are_asked_for_in_execute`: `Execute` carries the limit; `PortalSuspended` is `more`.
  - `the_sink_can_stop`: after `Go::Stop` the connection ends without reading the rest.
  - `copy_is_ended`; `a_statement_error_keeps_code_and_message`; `a_message_longer_than_it_says_is_a_protocol_error`; `a_server_that_goes_silent_times_out`.
  - `it_ends_with_rollback_and_terminate`.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p yard --test query_postgres` passes.
- [ ] **Step 5:** Commit `feat(yard): run one statement on Postgres that cannot write`.

**Acceptance:** the tests. Against a real PostgreSQL it is proved in Task 12.

---

### Task 4: `yard`: MongoDB

**Model:** Sonnet; Opus reviews what may run. **Needs:** Task 0. **Files:** `crates/yard/src/query/mongo.rs`; create `crates/yard/tests/query_mongo.rs`, `crates/yard/tests/support/mongo_script.rs`.

**Produces:**
- `pub fn command(text: &str, rows: u32, seconds: u32) -> Result<Command, Refusal>`, pure: the agent's JSON (relaxed extended JSON, one object, at most 1 MB, at most 100 levels deep) into the document that is sent.
  - The first key is the command, one of `find`, `aggregate`, `count`, `distinct`, `listCollections`, `listIndexes`, `listDatabases`, `collStats`, `dbStats`, or `explain` of one of these; any other is `Refusal::NotAllowed(name)`: "yard query only reads: NAME is not one of …".
  - Anywhere in it, a key `$out`, `$merge`, `$where`, `$function`, `$accumulator`: `Refusal::Writes(key)` or `Refusal::Script(key)`. Also refused as keys of the command itself: `$db`, `$readPreference`, `lsid`, `txnNumber`, `startTransaction`, `autocommit`, `writeConcern`, `bypassDocumentValidation`, `tailable`, `awaitData`, `noCursorTimeout`, `allowDiskUse: true` stays allowed.
  - Ours, set or replaced: `$db` (the server's `database`; `admin` for `listDatabases`), `maxTimeMS`; `find`: `limit` = the smaller of the agent's and `rows + 1`, `batchSize` the same (no `singleBatch`: with it the server hides that 16 MB cut the answer); `aggregate`: a last stage `{$limit: rows + 1}`, `cursor: {batchSize: rows + 1}`.
- `pub fn start(stream: Box<dyn Stream>, login: &Login, ask: AskSecret, limits: &Limits) -> Result<Session, Failed>`: `hello` with `saslSupportedMechs`; SCRAM-SHA-256, else SCRAM-SHA-1 (its password is MongoDB's MD5 form); always SCRAM, so nothing differs with `none`. The source of the login is `admin`. A deployment that needs no login never calls `ask`.
- `pub fn run(session: &mut Session, command: Command, sink: &mut dyn RowSink) -> Result<Ended, Failed>`: one `OP_MSG`, one answer. The first batch is the rows (a document a row; the columns are the keys of all rows, `--json` gives each whole); a cursor that stays open is ended with `killCursors`; `getMore` is never sent. Answers of the other commands are one row.
- `pub fn privileges(session: &mut Session) -> Result<bson::Document, Failed>`: `connectionStatus` with `showPrivileges: true`, for Task 6.
- `OP_MSG` only (wire version 6, MongoDB 3.6, or newer; older: `Failed::Unsupported`); one message at most 48 MB; every length checked; no compression.

- [ ] **Step 1:** Tests:
  - `only_reading_commands_pass`: a table of the nine and `explain` of them; `insert`, `update`, `delete`, `findAndModify`, `mapReduce`, `createIndexes`, `drop`, `eval`, `getMore`, `killCursors`, `hello`, `explain` of `update`: refused before anything is sent.
  - `a_writing_or_scripting_key_is_found_at_any_depth`: `$out` last, `$merge` in a `$facet`, `$where` in a filter inside `$lookup`, `$function` in `$expr`, `$accumulator` in `$group`.
  - `a_value_that_only_looks_like_one_passes`: `{"find":"c","filter":{"note":"$out"}}`.
  - `the_limit_is_ours`: `find` with `limit: 1000000`, with none, with 3; `aggregate` gets the last `$limit`; the agent's `$db`, `maxTimeMS` and `lsid` do not survive.
  - `listDatabases_goes_to_admin`; `deep_or_huge_input_is_refused`.
  - `scram_256_then_scram_1`, by what `hello` offers; the password is in no byte sent.
  - `an_open_cursor_is_killed_and_never_continued`.
  - `a_refused_login_is_refused_once`; `a_command_error_keeps_code_and_message`; `a_message_longer_than_it_says_is_a_protocol_error`.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p yard --test query_mongo` passes.
- [ ] **Step 5:** Commit `feat(yard): run one reading command on MongoDB`.

**Acceptance:** the tests. Against a real MongoDB it is proved in Task 12.

---

### Task 5: `yard`: TLS, the four ways of a certificate, and the way through a server

**Model:** Sonnet. **Needs:** Task 0 and the trial's verdict; `connect::forward_command` by its signature (Task 7). **Files:** `crates/yard/src/query/{transport,tls,through}.rs`; create `crates/yard/tests/query_tls.rs` (certificates made in the test with the provider itself or checked in as fixtures made by a script beside them, with the script), `crates/yard/tests/fixtures/fake-ssh-forward.sh`. In the fallback also what "If the trial fails" names.

**Produces:**
- `transport::direct(address: &str, port: u16, limit: Duration) -> Result<Box<dyn Stream>, NotReached>`: 10 seconds to connect; `NotReached { Refused, Timeout, Name }`, the details that exist.
- `through::open(ctx: &Ctx, session: &str, jump: &Server, target: (&str, u16)) -> Result<(Box<dyn Stream>, Tunnel), Failure>`: starts the `ssh` of `forward_command` in its own group with the supervisor of `connect.rs`; the stream is its stdin and stdout. `Tunnel` ends `ssh` on drop, and on a failure reports that server's result with `connect::outcome` as `yard connect` does. A `needs_you` jump server is not tried: the failure is "NAME goes through SERVER: " and that server's sentence. "stdio forwarding failed" on stderr (all that `LogLevel=ERROR` says, whatever the reason) is "SERVER did not forward to ADDRESS:PORT. It does not allow forwarding, or cannot reach it."; the jump server itself is then reported as logged in
- `tls::usable() -> Result<(), NoTls>`: `NoTls::Cpu` when the processor lacks what the provider needs (found out as the trial says, before the provider is touched), `NoTls::Build` in a build without TLS.
- `tls::connect(stream: Box<dyn Stream>, name: &str, trust: Trust, start: Start, show: &mut dyn FnMut(&[u8]) -> Result<Shown, Failure>) -> Result<Box<dyn Stream>, TlsFailed>`.
  - `Start::Postgres` sends `SSLRequest` and reads one byte (`N`: `TlsFailed::NotOffered`; anything after the `S` before the handshake is refused, the known injection); `Start::Direct` for MongoDB.
  - `Trust::Public` (the roots of `webpki-roots`), `Trust::Authority(Vec<Vec<u8>>)` (the DER from Core's lines): chain and name are verified; an IP address as the name is verified as one. `Trust::Pinned`: a verifier of our own that takes any certificate, checks the handshake's signature with the provider's algorithms, and hands the leaf over.
  - After the handshake and before a byte of the caller's, `show(leaf)` is called: Task 7 tells Core there (`trust: authority`, or the pinned comparison) and answers `Shown::Accepted`, `New` or `Changed`; only `Accepted` returns a stream.
  - TLS 1.2 and 1.3; no client certificate; no session tickets kept.
- `TlsFailed`: `NotOffered`, `UnknownAuthority`, `WrongName`, `Expired`, `NotAccepted(Shown)`, `Handshake`, `NoTls(NoTls)`.

- [ ] **Step 1:** Tests, with a TLS server of the same library in the test (its key made for the run):
  - `a_chain_under_the_given_authority_passes`, for an RSA and an ECDSA P-384 root; `under_another_authority_it_fails`; `a_wrong_name_fails`; `an_expired_certificate_fails`; `an_ip_address_is_verified_as_one`.
  - `nothing_of_ours_is_sent_before_show_says_accepted`: the server records every byte after the handshake; with `New`, `Changed`, and each failure above there are none.
  - `pinned_hands_over_the_leaf_and_needs_the_key`: a server that presents the certificate without owning its key fails the handshake.
  - `postgres_that_offers_no_tls_is_said`; `bytes_after_the_s_are_refused`.
  - `tls_12_and_13_both_work`.
  - `an_old_processor_is_a_sentence` (the feature test is behind a function the test replaces).
  - `the_forward_is_the_ssh_of_connect`: the stand-in records its arguments: `-W [addr]:port` form for IPv6, every option of `ssh_command`, no command; bytes pass both ways unchanged (1 MB).
  - `a_jump_server_that_needs_the_owner_is_not_started`; `a_refused_forward_is_said`; `dropping_the_tunnel_ends_ssh`.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p yard --test query_tls` and `scripts/test-critical.sh` pass.
- [ ] **Step 5:** Commit `feat(yard): verify a database's certificate before any login`.

**Acceptance:** the tests; the `cc` check green.

---

### Task 6: `yard`: the check of the login

**Model:** Sonnet. **Needs:** Task 0. **Files:** `crates/yard/src/query/access.rs`; tests in it.

**Produces** (pure but for the two calls it is handed):
- `pub const POSTGRES_CHECK: &'static str`: one statement, for `postgres::fixed`. It answers rows `(kind, name)` for: `rolsuper`, `rolcreaterole`, `rolcreatedb`, `rolreplication`, `rolbypassrls`; every role reached through `pg_auth_members`, recursively and whether inherited or not, that is not in the reading list (`pg_read_all_data`, `pg_read_all_settings`, `pg_read_all_stats`, `pg_stat_scan_tables`, `pg_monitor`, `rds_iam`) and is predefined (`pg_*`, `rds_superuser`, `rdsadmin`); `INSERT`, `UPDATE`, `DELETE`, `TRUNCATE` on any table, by the login or any of those roles (the first 20 tables by name, and the count); `MAINTAIN` where the version knows it (17 and newer; an older one must not fail on the word), a write right on single columns (`has_any_column_privilege`), `UPDATE` or `USAGE` on a sequence; `CREATE` on any schema outside `pg_catalog`, `information_schema` and the temporary ones, or on the database; relations, functions and schemas it owns; and, as notes: `SECURITY DEFINER` functions it may execute outside the system schemas, `dblink` or `postgres_fdw` installed. It works from PostgreSQL 12 on; a predefined role that a version lacks is no error.
- `pub fn of_postgres(rows: &[Vec<Option<String>>]) -> AccessReport`: findings as short sentences of ours with the database's names in quotes, plain, each at most 120 characters ("It is a superuser.", "It may insert into \"orders\" and 14 more tables.", "It may create in the schema \"public\"."); `reads_only` false when any finding is not a note.
- `pub const MONGO_READING: &[&str]`: the actions that are reading. It starts from `find`, `listCollections`, `listIndexes`, `listDatabases`, `collStats`, `dbStats`, `dbHash`, `killCursors`, `changeStream`, `planCacheRead`; the task completes it from what the built-in `read`, `readAnyDatabase` and `clusterMonitor` roles hold in the pinned MongoDB, asked with `rolesInfo` in a throwaway container, and writes the version beside it. An action that is not in the list is a finding: a list that is too short refuses a good login, and never lets a writing one pass.
- `pub fn of_mongo(status: &bson::Document) -> AccessReport`: every action of `authInfo.authenticatedUserPrivileges` outside the list, with its resource ("It may insert and remove in \"events\"."); a deployment without access control is "Everybody may do everything there: access control is off."
- `pub fn due(access: Option<&Access>, now: DateTime<Utc>) -> bool`: none, or older than a day.

- [ ] **Step 1:** Tests: `a_reading_login_has_no_finding`; `each_kind_of_right_is_named` (a table from rows to sentences); `many_tables_are_counted_not_listed`; `a_role_that_is_not_inherited_still_counts`; `rds_iam_and_the_reading_roles_pass`; `notes_do_not_refuse`; `a_name_with_control_characters_or_quotes_is_made_plain`; `mongo_read_passes_and_readWrite_is_named`; `mongo_without_access_control_is_said`; `a_check_is_due_after_a_day`.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p yard query::access` passes. The statement itself is proved in Task 12 against PostgreSQL 14 and the newest.
- [ ] **Step 5:** Commit `feat(yard): say whether a database login can write`.

**Acceptance:** the tests.

---

### Task 7: `yard query`, the try, and the list

**Model:** Sonnet. **Needs:** Task 0; Tasks 3 to 6 and 8 by their signatures, replaced in its tests by stand-ins behind `trait Database` and `trait Way`; point 8 of the trial. **Files:** `crates/yard/src/query/{mod,output}.rs`, `crates/yard/src/{connect,servers}.rs`; create `crates/yard/tests/query.rs` (a stand-in Core on a temporary socket, as `tests/connect.rs` has).

**Produces:**
- `query::QueryArgs { name, statement: Option<String>, rows: Option<u32>, timeout: Option<u32>, json: bool, session: Option<String> }` (Task 0 made the command); `query::run(ctx, args) -> i32`; `query::check(ctx, session, list, server) -> i32` for the try.
- The order of `run`, each step ending the call with its sentence and exit code 255:
  1. The list; the server by name (case ignored); not a database: "NAME is a server. Use `yard connect NAME`."; `usable`; `needs_you` is not tried (the check passes it only for the certificate, as `--check` does for a host key today; never for `refused` or `can_write`).
  2. The statement from the argument or stdin (at most 1 MB, UTF-8); for `mongodb`, `mongo::command` refuses before anything connects. `--rows` and `--timeout` only lower the owner's limits.
  3. A new attempt. `tls::usable` unless `none`. `aws_sso`: the token of Task 8, before connecting.
  4. The way: `transport::direct`, or `through::open` with the jump server from the same list.
  5. TLS by `tls.mode`: for `ca`, first `servers.host_key` without a key for the CA lines; `show` sends the leaf with `trust: authority`, or without for `pinned` and maps the answer as `rdp::Attempt::show` does. For `none`: `servers.host_key` with `trust: none`.
  6. The login. The secret is asked from Core (`servers.secret`, prompt = the protocol) only inside the closure the client calls. After the login: `servers.result` `ok`, without `access` when no check is due.
  7. When `access::due`, or for a check: the check on this connection, then `servers.result` `ok` with `access`. A login that can write: the statement is not sent; "NAME: This login can write: …".
  8. The statement, through `output`; then how it ended on stderr ("500 rows shown; there are more.", "Stopped after 30 seconds.", "Cut at 1 MB.").
- A timer of `yard` ends the call at the limit plus 5 seconds whatever the database does (Postgres: `cancel` first); SIGINT and SIGTERM end it the same way; the list is asked every 15 seconds and a removed or revised server ends it, as `connect::watch` does.
- Exit codes: 0; 1 for `Failed::Database` with "CODE: MESSAGE" of the database on stderr, plain; 255 otherwise with `yard query: NAME: SENTENCE`.
- What is reported to Core: `refused`, `host_key`, `unreachable` with its detail, `aws_login`, `no_tls`, and `failed` with words of `yard` only.
- `output::Table` (a `RowSink`): the header and rows by the design's rules; `--json`: one object a line; a value over 2,000 characters is cut with `…`; the whole at 1 MB (`Go::Stop`); `databases::hides` turns a value into `[hidden]`, for MongoDB at every depth of a document; bytes that are no UTF-8 are written as `\x` and hex.
- `connect.rs`: `pub fn forward_command(server: &Server, attempt: &str, yard: &Path, target: (&str, u16)) -> Result<SshCommand, Failure>`: `ssh_command` with no command and no terminal, and `-W` with the target as one argument (`[v6]:port`); the target is checked again by `address_problem`. The trial found that `LocalCommand` runs with `-W` but shares the tunnel's stdin and stdout: `forward_command` appends `</dev/null >/dev/null` to it, and a test proves that a talking one puts no byte into the stream. (Not needed any more: if the trial found that `LocalCommand` does not run with `-W`, `through.rs` is told so here: `forward_command` leaves it out, and the caller reports that server's `ok` after the first byte came back.)
- `connect.rs`, `connect`: a database with `--check` goes to `query::check`; without, "NAME is a database. Use `yard query NAME`."
- `servers.rs`: the list shows `Postgres` / `MongoDB`, `user@address / database`, and the state, with "Reads only" for a `ready` database. (A `yard` of the servers release says of a database "uses postgres, which this `yard` cannot connect to"; that stays.)

- [ ] **Step 1:** Tests:
  - `the_calls_come_in_the_order_of_the_contract`, for each `tls.mode`: what the stand-in Core saw, with one attempt in all of them and the list's revision.
  - `the_secret_is_asked_only_when_the_database_asks`, and is in no argument, variable or output (the stand-in database records what it got; the process' own `/proc/self/environ` and arguments are read).
  - `a_certificate_core_does_not_accept_ends_before_the_login`: new, changed; reported as `host_key`.
  - `a_check_runs_when_due_and_not_before`: no `access`, one of yesterday, one of an hour ago.
  - `a_login_that_can_write_runs_no_statement`: the stand-in database got the check and nothing after; exit 255; the result carries `access`.
  - `a_database_that_needs_the_owner_is_not_tried`, for `refused` and `can_write`, also with `--check`; a certificate problem is tried with `--check` only.
  - `the_agents_limits_only_lower_the_owners`.
  - `the_statement_comes_from_stdin_when_left_out`; two megabytes are refused.
  - `the_time_limit_ends_the_call` (a stand-in that never answers; within the limit plus 6 seconds; a cancel was sent).
  - `a_removed_or_revised_database_ends_the_call`.
  - `exit_codes_tell_a_wrong_statement_from_a_database_that_cannot_be_used`.
  - `output_is_tabs_with_escapes`, `json_is_one_object_a_line`, `long_values_and_the_whole_are_cut_and_said`, `hidden_columns_are_hidden_by_name_at_any_depth`, `control_characters_never_reach_the_terminal`.
  - `connect_sends_a_database_to_query_and_says_so_without_check`; `query_says_so_for_a_server`.
  - `the_forward_command_is_the_one_of_connect_plus_w`; a target `-oProxyCommand=x` is refused.
  - `the_list_names_a_database_and_its_state`.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p yard` passes.
- [ ] **Step 5:** Commit `feat(yard): let an agent read a database by its name`.

**Acceptance:** the tests; `tests/connect.rs` and `tests/rdp.rs` unchanged and green.

---

### Task 8: `yard`: the AWS login for Postgres

**Model:** Sonnet. **Needs:** Task 0. **Files:** `crates/yard/src/query/aws.rs`; create `crates/yard/tests/query_aws.rs`, `crates/yard/tests/fixtures/fake-aws.sh`.

**Produces:**
- `pub fn token(login: &AwsLogin, address: &str, port: u16, user: &str) -> Result<Secret, AwsFailed>`: finds `aws` (`SWITCHYARD_AWS` for tests, else `tools::locate`); asks `aws configure get` for `sso_session`, `sso_start_url`, `role_arn`, `credential_process` of the profile and refuses one that is not plain SSO (`AwsFailed::NotSso`); runs `aws rds generate-db-auth-token --hostname ADDRESS --port PORT --username USER --region REGION --profile PROFILE`, each value one argument after its option, with a limit of 20 seconds, stdin closed, stderr read and dropped but for the test of expiry; the token is stdout without its line end, at most 8 KB.
- `AwsFailed`: `NoProgram`, `NotSso`, `Expired` (the CLI's words for an expired or missing SSO token, as the AWS Inbox tells them apart in `crates/secrets/src/aws.rs`: the same list of phrases, copied with a note where from), `Failed`. Task 7 reports `aws_login` (detail `profile` for `NotSso`), `no_program`, `failed`.
- `aws sso login` is never run; no role is assumed; no AWS key is read by `yard`.

- [ ] **Step 1:** Tests with the stand-in: `the_token_is_asked_with_each_value_as_one_argument` (also a user `-x` can only be a value); `the_token_is_in_no_argument_and_no_variable_of_anything_started_after`; `a_profile_that_assumes_a_role_or_runs_a_process_is_refused`; `a_profile_with_keys_and_no_sso_is_refused`; `an_expired_login_is_told_apart_from_a_failure`; `no_aws_program_is_said`; `a_slow_aws_is_ended`.
- [ ] **Step 2:** They fail: stubs. **Step 3:** Implement. **Step 4:** `cargo test -p yard --test query_aws` passes.
- [ ] **Step 5:** Commit `feat(yard): log in to RDS with the owner's AWS login`.

**Acceptance:** the tests. That RDS takes the token is the owner's first try.

---

### Tasks 9, 10, 11: the three apps

One task for each app, side by side, each **Sonnet**, each needing only Task 0 (the fixture `crates/proto/tests/fixtures/databases.json` is the answer all three draw). The pictures of the design are binding; where a toolkit forces a difference the task says so. The three show the same words, and none makes a sentence of its own: states, problems, findings and the text to copy are Core's.

**Common behaviour:**
- Without the capability `databases`, or with an empty `database_protocols`: no "Add database"; a database row that comes anyway is shown as an unknown protocol is today.
- "Add database" opens the form of the design. Kind from `database_protocols`; port empty means the default; "AWS login" only for Postgres, and then profile and region in place of the password; "Reach it" lists "Directly" and the SSH servers of this list; "Certificate" lists the four ways, "None" only when a server is chosen; "A CA file" opens the system's file chooser, the app reads at most 512 KB and sends the text with the file's name; limits with the defaults; "Hide columns" as words separated by commas.
- A refusal with `data.field` is shown beside its field, for the new field words too.
- The row: the protocol's tag (`Postgres`, `MongoDB`), `user@address / database`, the state: "Reads only · TIME" for `ready` with `access.reads_only`; `problem.text` otherwise; a second line "through NAME · N s, N rows"; `access.findings` under a row that can write, at most five and "and N more". Buttons: Try, Edit, Remove; "Accept certificate" for `pinned` as RDP has it; never "Open".
- "How to make a login that can only read" shows `database_howto[kind]` with a copy button.
- The password field behaves as a server's: never read back, Replace, Forget.

**Task 9, KDE.** Files: create `apps/kde/src/qml/DatabaseForm.qml`; modify `apps/kde/src/models/servers.{cpp,h}` (the new fields as roles; `saveDatabase`), `apps/kde/src/qml/{ServerRow,ServersTab}.qml`, `apps/kde/src/testing/fakeservers.cpp`, `apps/kde/tests/tst_servers.cpp`, `apps/kde/src/CMakeLists.txt` (the QML file). Tests: `aDatabaseRowShowsReadsOnly`, `aLoginThatCanWriteShowsItsFindings`, `theFormSendsWhatTheContractNames` (the stand-in records `servers.save`; one case for each certificate way and for the AWS login), `noneIsOfferedOnlyThroughAServer`, `awsLoginIsPostgresOnly`, `aFieldRefusalStandsBesideItsField`, `withoutTheCapabilityNothingIsOffered`, `theCaTextIsSentAndNeverShown`. Run with the app's test target as `tst_servers` runs today. Commit `feat(kde): add a database to an agent's servers`.

**Task 10, GNOME.** Files: create `apps/gnome/app/src/database_form.rs`; modify `apps/gnome/core/src/servers.rs` (types), `apps/gnome/core/src/controller/servers.rs`, `apps/gnome/core/src/testing/fake_servers.rs`, `apps/gnome/app/src/{servers_tab,servers_tests}.rs`, and the one `mod` line of the app's `main.rs` or `lib.rs`. The same eight tests by their Rust names (`a_database_row_shows_reads_only`, …). `cargo test` in `apps/gnome` as today. Commit `feat(gnome): add a database to an agent's servers`.

**Task 11, macOS.** Files: create `apps/macos/Sources/Switchyard/DatabaseForm.swift`; modify `apps/macos/Sources/SwitchyardKit/{ServerModels,Servers}.swift` (types; `DatabaseDraft` with its `input()` and the rules of what is offered: `certificateWays(through:)`, `signInWays(kind:)`), `apps/macos/Sources/FakeCoreKit/FakeServers.swift`, `apps/macos/Sources/Switchyard/{ServersTab,ScenarioServers}.swift`, `apps/macos/Tests/SwitchyardKitTests/ServersTests.swift`. Everything that decides is in Kit and tested **on Linux** with `swift test --filter SwitchyardKitTests` (the eight tests, as far as they need no view: what a row says, what the draft sends, what is offered). The views are thin. **The Mac is one computer for all five features:** this task does not use it. The views are built, the scenario pictures taken and `SwitchyardAppTests` run in the one Mac run of wave 2, together with the other features, by the coordinator; what that run finds comes back as one round of fixes. It also builds `yard` for the Mac with the TLS provider (the trial only checked that it compiles). Commit `feat(macos): add a database to an agent's servers`.

**Acceptance for each:** its tests; the app's existing servers tests unchanged and green; a picture of the form and of the three rows of the design, from the stand-in.

---

### Task 12: Real Postgres and MongoDB in containers

**Model:** Sonnet. **Needs:** nothing for its first part; Tasks 1 to 8 merged for the second. **Files:** create `scripts/databases-real.sh`, `scripts/databases-real/{Dockerfile.postgres,Dockerfile.mongo,make-certs.sh,postgres-init.sql,mongo-init.js,fake-aws.sh}`, `.github/workflows/databases.yml` (nightly and by hand, never for a pull request, on no Mac: the shape of `servers.yml`). It uses the Core image and the sshd image of `scripts/servers-real/` by reference and changes nothing there.

**The script** has the form of `scripts/servers-real.sh`: `set -euo pipefail`, usage, `--databases-only`, exit codes 0, 1, 2, 3, 130; a Docker network without a way out; passwords and certificates made for the run; everything removed at the end, also after a failure; PASS and FAIL lines from `scenario_*` functions. Images are pinned by tag and digest: the newest PostgreSQL (the design's trials used 19.0), PostgreSQL 14 for the old rule of `public`, one MongoDB (a replica set of one, with access control). If the Floci image the AWS tests use offers RDS with IAM login or DocumentDB, one scenario uses it; the task finds out and says so either way.

**Part one, the databases alone** (with `psql` and `mongosh` of the images, so that the facts the design rests on are proved before Switchyard is in it):
- two statements in one `Parse` fail; `Execute` with a row count stops there;
- inside `BEGIN READ ONLY` after a `SELECT 1`, with a login that may write: `INSERT`, `UPDATE`, `DELETE`, `TRUNCATE`, DDL, `nextval`, `CREATE TEMP TABLE`, `SELECT … FOR UPDATE`, `EXPLAIN ANALYZE INSERT`, a `DO` block that writes, a `SECURITY DEFINER` function that writes, `SET TRANSACTION READ WRITE`, `COMMIT` inside `DO`: each fails; `COPY … TO PROGRAM` as superuser runs (the row of "does not hold");
- a statement cannot lift `statement_timeout` for itself;
- MongoDB: the built-in `read` role has exactly the actions of `access::MONGO_READING` or fewer; `$out` and `$merge` need rights `read` lacks; `connectionStatus` shows the privileges.

**Part two, through Core and `yard query`** (an agent's computer, Core, the databases, an sshd):
- every row of "What makes it read only", once with a login that can only read (rows come) and once with one that can write (refused: `can_write`, with the findings; no statement in the database's log);
- PostgreSQL 14: a fresh login is named for `public`; after the `REVOKE` of the text to copy it reads only;
- a role reached only by `SET ROLE` is found;
- `'SELECT 1; DROP TABLE t'`, `COPY t TO PROGRAM 'id'`, `{"insert":…}`, a pipeline with `$out`: refused, and the table is there;
- limits: 500 rows of 10,000 and the sentence; a `pg_sleep` and a `$where`-free slow aggregate stopped at the limit, and gone from `pg_stat_activity` / `currentOp` afterwards; 1 MB; a 5,000-character value;
- hidden columns; `--json`;
- certificates: a CA (RSA and P-384), a wrong name, another authority, a pinned one accepted in "the app" (by `servers.accept_key`), a changed one: in each failing case the database's log shows no login attempt; `none` directly is refused at save; `none` through the sshd with SCRAM works, and with `password_encryption=md5` and `pg_hba` `password` it is refused with nothing sent;
- through the sshd: rows come; a jump server whose key is not accepted stops it with that server's sentence; an sshd with `AllowTcpForwarding no` gives the sentence;
- the password: in no command line or environment on the agent's computer (read from `/proc` while a slow query runs), in no file or log of Core; ten tries with a wrong password are one failed login in the database's log; three logins that never finish hold it;
- a secret goes out only after the certificate, once; a changed `tls` ends a running query;
- an agent in review keeps the password; a finished one loses it;
- the stand-in `aws`: its token reaches Postgres as the password, inside TLS only; an expired login gives the sentence;
- a host: the same query from a second container with a Runner, through the link.

- [ ] **Step 1:** Part one, green alone (`--databases-only`). **Step 2:** Part two, as the tasks are merged; each scenario fails first for the reason it tests (run once with the stubs). **Step 3:** Green three times in a row; the workflow. **Step 4:** Commit `test: read real Postgres and MongoDB through an agent's database login`.

**Acceptance:** three green runs in a row, locally and in the workflow; a failed scenario names itself.

---

### Task 13: The guide

**Model:** Haiku; Sonnet reads it. **Needs:** everything merged. **Files:** `docs/servers.md` (a part "Databases" and rows in "When something does not work"), the release notes file of the coming version in `docs/releases` if the coordinator has made it.

Written for the owner, in the style of `docs/servers.md`: add a database; the two texts to copy; the four ways of a certificate and where Amazon's bundle is; through a server; the AWS login and what it needs (`rds_iam`, an SSO profile where the agent runs, `aws` there); what the agent can do; limits and "use a replica"; hidden columns and that they are no barrier; personal data and where a result ends up; "What this does not protect" (the design's first paragraph of "What makes it read only", and its "Does not hold" column, in plain words); every sentence of the design's table of failures with what to do; what is not tested against AWS; in the fallback, what hosts cannot do. No sentence that the tests or the design do not carry.

- [ ] **Step 1:** Write. **Step 2:** Every sentence the apps and `yard` can show is in the table, checked by a `grep` of the sources for the texts. **Step 3:** Commit `docs: say how an agent reads a database`.

**Acceptance:** the check of Step 2; no broken link.

---

## What needs the owner's hand

- Nothing before the build: the trial, the tasks and the tests need no account and no click.
- The one run on the Mac, shared with the other four features.
- After the build: a login that can only read, made by the owner on a database of their own with the text to copy, and one look at an agent counting rows there ("Done when" of the design).
- RDS, Aurora and DocumentDB are not tested against AWS. The owner's first try there is the test: for RDS a user with `rds_iam`, an SSO profile, and `aws sso login` on the agent's computer.
- Leave for TypeSafe's live calls, if the scores are wanted; and the choice whether to run `/agentic-top10-review` on the diff before the merge.
