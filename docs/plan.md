# Switchyard v1 implementation plan

Covers M1 to M7 of [design.md](design.md). [api.md](api.md) and `crates/proto` are the shared contract. Each task owns its directory, so tasks run in parallel; T9 joins them.

## Rules for every task

- Edit only the directories you own. If the contract is wrong, report it instead of changing it.
- Tests first for behaviour. Use fakes for networks and secret stores; use real git and tmux in temp dirs.
- tmux tests use a unique `-L` server name and kill only that server.
- No secret values in logs, errors, test output or command-line arguments.
- Pass subprocess arguments as argv. Never build a shell string from ticket, branch or path text.
- Rust gate: `cargo fmt --check`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo test -p <crate>`.

## Tasks

### T1 `crates/policies`
- `balanced_profile() -> PolicyProfile`: exactly the table in design 8.1. Blocked rows are not approvable; ask rows are.
- `classify(&HookCheck, &Context) -> Vec<Classified{capability, detail}>` for Claude and Codex tool names. `Context` has workspace root, own branch, profile. Shell commands are split on operators, substitutions and wrappers (`env`, `sudo`, `bash -c`, `xargs`); every part is classified.
- `evaluate(&HookCheck, &Context, overrides, session_grants) -> HookVerdict`: strictest result wins (block > ask > allow). Unparseable commands and unknown tools are `ask`.
- `validate_overrides(profile, overrides) -> Result<(), PolicyError>`: rejects loosening a non-approvable rule.
- `claude_settings(...) -> serde_json::Value` and `codex_config(...) -> CodexLaunch{args, config_toml}`. Hook command path is a parameter.
- Cases: path traversal and symlink escape; `git push origin HEAD:main`; `git -C`; `gh pr merge`; `aws` read vs write verbs with prod and non-prod profiles; `terraform apply` behind `bash -c`; `op read`; `aws secretsmanager get-secret-value`; `yard approve`.

### T2 `crates/store`
- `Store::open(path)`, `Store::open_in_memory()`, `Send + Sync`, versioned migrations, WAL, file mode 0600.
- get/list/upsert/delete for every entity; `Settings` as a single row; seeds nothing itself.
- `upsert_source_item` preserves seen/dismissed and fills `changes` when title, status or body differ (which also clears seen).
- `decide_approval` is atomic: the second decision returns `StoreError::Conflict`.
- `append_usage(session_id, day, usage)` and `usage_for_day(day)`.

### T3 `crates/workspace`
- `git`: create/remove worktree, branch naming (`DO-4631-dev-mongo-to-docdb`, `scratch/<date>-<n>`), diff vs base including untracked files, scratch `git init`, graduate (move, keep history, import commit), discard. Removal refuses paths outside the configured root, and dirty worktrees unless forced. `.switchyard/` is ignored via `git rev-parse --git-path info/exclude` resolution.
- `tmux`: `Tmux::new(server_name)`: new session with cwd/env/argv, attach argv, exists, kill, capture pane, send keys, pane-dead status.
- `launch`: argv and env for `claude` and `codex` from a `LaunchSpec`.
- `state`: `infer_state(pane_text, last_event, pane_dead) -> Option<(SessionState, Option<WaitingReason>)>`, pure.
- `rules`: `discover(agent, home, repo, cwd) -> Vec<RuleFile>`.

### T4 `crates/secrets`
- `Broker` with injectable `CommandRunner`; `aws_credentials(binding, session_id, user) -> AwsProcessCredentials` (Version 1 JSON): AssumeRole with SourceIdentity, session tags and 900 s TTL, cached until 5 minutes before expiry. Uses the `aws` CLI with explicit profile and region.
- `git_credential(operation, input)`: answers `get` for allowed hosts only; `store` and `erase` are no-ops.
- `resolve(binding)` for 1Password (`op read`), Keychain, KWallet; a redacting `Secret` type.
- `connector_token(source)` and `set_connector_token(source, Secret)`.
- `aws_config_file(bindings, yard_path, session_id) -> String` using `credential_process`.
- `sso_status(profile) -> SsoStatus{Valid{expires_at}, Expired}`.

### T5 `crates/intake`
- `Source` trait with `JiraSource`, `GithubSource`, `SlackSource` over an injectable HTTP client: `poll() -> Vec<SourceItem>`, `comment(item, body)`. Pagination, `Retry-After`, tokens only in headers.
- `brief::render(item, related) -> String`, with source content fenced as untrusted data.
- `finish`: `draft_pr(...)`, `tagged_comment(...)` ending in "🤖 via Switchyard".
- `obsidian::export(dir, session, notes) -> PathBuf`: frontmatter as in design 14, sanitized filename, no silent overwrite.
- `usage`: parse Claude transcripts and Codex sessions into `TokenUsage`. Unknown model means zero cost, not a guess.
- Check the current Slack docs for saved items and reaction scopes; record the answer in `docs/slack.md`.

### T6 `apps/macos`
- SwiftPM app, Swift 6, macOS 15+, Ghostty's terminal library. `SwitchyardKit` (models, client with reconnect, observable store) is separate from the UI and tested against a fake socket server.
- All of design 12.1, 12.2 and 12.5, plus 13. The terminal runs `yard attach <id>`. Script to assemble `Switchyard.app`.

### T7 `apps/kde`
- CMake, Qt 6, Kirigami, KF6. A C++ client library with QtTest tests, and QML UI. All of design 12.1, 12.3 and 12.5.
- Builds and tests in a Docker image from a pinned tag, committed as `apps/kde/Dockerfile.build`.

### T10 `apps/gnome`
- Rust, gtk4-rs, libadwaita, vte4, in its own Cargo workspace so macOS builds don't need GTK. Reuses `switchyard-proto`. All of design 12.1, 12.4 and 12.5, plus 13.
- Client, store and view models are a library without GTK, tested against a fake socket server.
- Builds and tests in a container on Ubuntu 24.04, the oldest supported release, committed as `apps/gnome/Dockerfile.build`.

### T11 `crates/extensions`
- `Extensions` with an injectable command runner: list, detail, available, install, update, remove, toggle, marketplaces, for Claude Code and Codex.
- Reads files for display and uses the CLIs' own commands for every change. Never edits their config files by hand when a command exists.
- Names, sources and ids are validated before they reach argv. Removal goes through the CLI, or is limited to a skill's own folder.

### T8 `packaging`, `.github`
- launchd plist, systemd user units for Core and Runner, `.deb` metadata, Homebrew cask template, install script. CI: Rust on macOS and Linux, Swift build and test, KDE container build.

### T9 `crates/core`, `crates/yard`, `crates/runner`
- Core: server, event bus, orchestration, approvals, pollers, SSO watch, restart recovery.
- `yard`: `attach`, `new`, `list`, `approve`, `deny`, `host add|list|remove`, `hook check|event`, `creds aws|git`.
- Runner: executes workspace operations for a remote Core over an SSH-forwarded socket and forwards hook and credential calls back. Stores nothing.
- Starts with the server, `yard` and runner transport against the contract, then integrates T1 to T5 once merged.

## Acceptance

1. `cargo test --workspace` and clippy pass on macOS and Linux.
2. End to end with a fake agent binary, real tmux and real git: create scratch, gated call, approve, finish, discard; create worktree, diff, finish; restart Core and recover.
3. The macOS app builds, launches and shows live sessions from a running Core.
4. The KDE app builds and its tests pass in the container.
5. The GNOME app builds and its tests pass in the container; the package installs on Ubuntu 24.04, Ubuntu 26.04 and Debian 13.
6. An independent review of security-sensitive paths has no open important findings.

Needs the owner's accounts, so not verifiable here: live Jira and Slack polling, AWS agent roles, 1Password service account, signing and notarization, and a real remote host.
