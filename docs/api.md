# Switchyard Core API

JSON-RPC 2.0 over a Unix socket, one JSON object per line. The Rust types in `crates/proto` are authoritative; the Swift and Qt clients mirror them. Fields and enum values are snake_case, times are RFC 3339 UTC, optional fields may be null or absent.

Socket: `$SWITCHYARD_SOCKET` if set, else `~/Library/Application Support/Switchyard/core.sock` (macOS) or `$XDG_RUNTIME_DIR/switchyard.sock` (Linux). Mode 0600; the daemon rejects peers with a different UID.

Request ids are unsigned integers. Requests on one connection may be answered out of order. After `events.subscribe`, the connection also receives `{"jsonrpc":"2.0","method":"event","params":<Event>}`, where Event is `{"type":"session_changed","data":{...}}`. After a reconnect, clients re-list; missed events are not replayed.

"Admin" methods need an `admin_token` param from `admin.unlock`, otherwise they fail with -32002. The client performs Touch ID / KWallet unlock first. This guards against accidental changes and agents using the socket; it is not a boundary against arbitrary code running as the same user.

| Method | Params | Result |
|---|---|---|
| `system.ping` | none | `{version}` |
| `events.subscribe` | none | `{}` |
| `admin.unlock` | none | `{admin_token, expires_at}` (5 minutes) |
| `sessions.list` | none | `Session[]` |
| `sessions.get` | `{id}` | `Session` |
| `sessions.create` | `CreateSession` | `Session` (state `preparing`, returned at once; Core prepares in the background and ends in `running`/`planning`, or `failed` with `failure_reason`) |
| `policies.known_gaps` | `{agent, host?}` | `string[]`: what the sandbox of a new agent on that host does not cover (remote hosts count as Linux) |
| `sessions.attach_command` | `{id}` | `{argv: string[]}`; `argv[0]` is an absolute path (tmux beside Core, else on PATH; `ssh` for remote hosts) |
| `sessions.approve_plan` | `{id}` | `Session` (-32005 unless `waiting_on_me`/`plan_ready`) |
| `sessions.request_plan_changes` | `{id, note}` | `Session` |
| `sessions.retry` | `{id, start_over?, trust_project_hooks?, isolate_project?}` | `Session` (see "Agents keep their state" and "Repository hooks") |
| `sessions.finish` | `{id, steps?: FinishSteps}` | `{session, warnings: string[]}` |
| `sessions.graduate` | `{id, destination?}` | `Session` |
| `sessions.discard` | `{id}` | `{}`. Scratch sessions; or any session whose agent never started (`needs_project_consent`, or failed while preparing): only the worktree and branch Core created are removed (refused if the worktree has changes), never a folder the owner supplied. A worktree or folder session whose agent ran needs `sessions.finish` (conflict error says so). |
| `sessions.remove` | `{ids: string[]}` (1 to 1000) | `{removed: string[], kept: {id, reason}[]}`. Local socket only, never an agent's. Takes sessions off the list for good (see "Removing sessions"). |
| `sessions.link_source` | `{id, source_item_id}` | `Session` |
| `sessions.set_overrides` | `{id, overrides}` | `Session` |
| `sessions.brief`, `sessions.plan` | `{id}` | `{markdown: string or null}` |
| `sessions.diff` | `{id}` | `{base, patch}` |
| `sessions.rules` | `{id}` | `RuleFile[]`, global to folder |
| `approvals.list` | `{session_id?, pending_only?}` | `Approval[]` |
| `approvals.decide` | `DecideApproval` | `Approval` (-32005 if already decided) |
| `hook.check` | `HookCheck` | `HookVerdict` |
| `hook.event` | `HookEvent` | `{}` |
| `creds.aws` | `{session_id, binding}` | AWS `credential_process` JSON |
| `creds.git` | `{session_id, operation, input}` | `{output}` |
| `inbox.list` | `{include_dismissed?}` | `SourceItem[]` |
| `inbox.refresh` | none | `{errors: string[]}` |
| `inbox.mark_seen`, `inbox.dismiss` | `{id}` | `SourceItem` |
| `policies.list` | none | `PolicyProfile[]` |
| `policies.save` (admin) | `{profile}` | `PolicyProfile` |
| `policies.delete` (admin) | `{name}` | `{}` |
| `settings.get` | none | `Settings` |
| `settings.save` (admin) | `{settings}` | `Settings` |
| `extensions.warnings` | none | `string[]`: what the most recent `extensions.list`, `extensions.available` or `marketplaces.list` could not read, in plain words (see "Skills and plugins") |
| `agents.programs` | none | `AgentProgram[]`, Claude Code then Codex; this computer only (see "Finding the agent programs") |
| `credentials.list` | none | `CredentialBinding[]` |
| `credentials.save` (admin) | `{binding}` | `CredentialBinding` |
| `credentials.delete` (admin) | `{name}` | `{}` |
| `hosts.list` | none | `Host[]` |
| `hosts.add` (admin) | `{name, ssh_target}` | `Host` |
| `hosts.remove` (admin) | `{name}` | `{}` |
| `repos.list` | none | `RepoConfig[]` |
| `repos.save` | `{repo}` | `RepoConfig` |
| `extensions.list` | `{agent?, repo_path?, session_id?}` | `Extension[]`; with `session_id`, what that agent sees |
| `extensions.get` | `{id}` | `ExtensionDetail` |
| `extensions.set_enabled` (admin) | `{id, enabled}` | `Extension` |
| `extensions.available` | `{agent?, query?}` | `AvailablePlugin[]` |
| `extensions.install` (admin) | `{agent, name, marketplace}` | `Extension` |
| `extensions.update` (admin) | `{id}` | `Extension` |
| `extensions.remove` (admin) | `{id}` | `{}` |
| `marketplaces.list` | none | `Marketplace[]` |
| `marketplaces.add` (admin) | `{agent, source}` | `Marketplace` |
| `marketplaces.remove` (admin) | `{agent, name}` | `{}` |
| `notes.list` | `{session_id}` | `Note[]` |
| `notes.export` | `{session_id}` | `{path}` |
| `usage.summary` | `{day?: "YYYY-MM-DD"}` (a local calendar day; default today) | `{total: TokenUsage, by_session: {id: TokenUsage}, unpriced_models: string[]}` |
| `usage.history` | `{days: 1..=366}` | `UsageHistory` (see "Usage history") |
| `machine.status` | `{period: "hour" or "day"}` | `MachineStatus` (see "Machine") |
| `tool_files.list` | none | `ToolFile[]` (see "Files of the AI tools") |
| `tool_files.read` | `{id}` | `{file: ToolFile, content: string, revision: string or null}` |
| `tool_files.save` (admin) | `{id, content, revision: string or null}` | `{file, content, revision}`; -32005 if the file changed since `revision`, -32602 if a settings file would not parse |
| `connectors.list` | none | `{name, is_set}[]` for `jira`, `github`, `slack`, `onepassword`; never values |
| `connectors.set_token` (admin) | `{name, token}` | `{}`; stored in the platform secret store, never echoed or logged |
| `updates.status` | none | `UpdateStatus` |
| `updates.check` | none | `UpdateStatus`, after looking for a new release now |
| `updates.install` | `{version}` | `UpdateStatus`, at once; the rest arrives as `update_changed` events (see "Updates") |
| `workspace.suggest` | `{source_item_id?, text?, agent?}` (one of the first two) | `WorkspaceSuggestion` (see "Suggested repository"); -32001 for an unknown item. App socket only |

New in this revision, all additive: `Session.failure_reason` (string or null, set when `state` is `failed`); `TokenUsage.unpriced_models` (models seen in the transcripts with no price; their cost counts as 0, so the total is a lower bound); `connectors.*`. Clients must ignore unknown fields and default these when absent.

"Send to agent" is `sessions.create` with a `source_item_id`.

## Suggested repository

`workspace.suggest` proposes which repository on this computer a new agent needs. It never fails because a suggestion failed: that is an answer with `method: "none"` and a `problem` in words. It is not on an agent's socket (-32003).

`WorkspaceSuggestion`: `primary` (`{path, name}` or null), `also` (other `{path, name}` the work may touch, at most 5), `confidence` (`high`, `medium`, `low`, `none`), `reason` (one plain line, at most 200 characters; untrusted, show it as text), `method` (`link`, `agent`, `none`), `problem` (string or null).

- **Candidates**: saved repositories (`repos.list`), repositories of earlier local sessions, and git repositories directly inside the folders those live in and inside `graduate_root`. Never the children of the home folder (or of a folder above it), no deeper walk, no links followed, no worktrees; at most 200, most recently used first.
- **`link`**: the item's URL, else its text, names a pull request, issue or repository URL whose host and `owner/name` are the origin of exactly one candidate. No program runs. Two candidates with the same origin, or several repositories in the text, are not a match.
- **`agent`**: otherwise one headless call to `claude` or `codex` (`agent`, default `default_agent`; the program is the one `agents.programs` shows) chooses by id (`r1`, `r2`, ...). An id that is not in the list is dropped, so ticket text can only choose among known repositories, never produce a path. It runs in a new empty private folder with a small environment (no AWS or other credentials). Claude Code runs with the smallest model and no tools. Codex runs read-only with its shell, web search, plugins, apps and browser features turned off, in a private `CODEX_HOME` that holds only a link to the owner's login, so the owner's own `AGENTS.md`, skills and settings are not read and nothing is written into `~/.codex`; a feature is turned off by name only when the installed `codex features list` shows it (an unknown name is an error). An older CLI that refuses one of the other options gives a `problem`; it is never run with fewer limits. The whole call, waiting for a place included, is limited to 25 seconds; then the program and its child processes are killed. At most 2 programs run at once; callers asking about the same item share one run and its result; a newer question typed into a form (no inbox item) replaces an older one that is still waiting. Answers are kept in memory for an item and its `updated_at`, and are asked for again when the item, its text or the repositories change. Stopping Core ends a running call at once; Core empties `<data>/suggest` when it starts.
- **`none`**: no program, an error, unreadable output or no answer in time: `problem` says which.

Setting `suggest_workspace` (default true; old stored settings load with it on). Off: only the link rule applies and nothing is sent anywhere.

What is sent to the AI provider (Anthropic for Claude Code, OpenAI for Codex, through the owner's own login): the text of the item (title and body, or the typed text, cut at 8 KB) and, for each candidate, its folder name, the last two parts of the path of its `origin` (`owner/name`; never a user name or password, never the full URL) and a description of at most 200 characters (first heading and first sentence of its README). Paths of repositories and file contents are not sent. Measured with the installed versions (Claude Code 2.1.355, Codex 0.163.0) by pointing each at a local capture server, the requests also carry what the CLI adds on its own:

- Claude Code: the path of its working folder (a private folder under `<data>/suggest`, so the path of Core's data directory and with it the owner's user name), the platform, shell and OS version, and the e-mail address of the logged-in account. The owner's `CLAUDE.md` and home folder are not sent.
- Codex: nothing of the owner's folders, `AGENTS.md`, skills or time zone (see above). Its own tool and instruction text is sent, as for any Codex call.

Neither CLI keeps a conversation (`--no-session-persistence`, `--ephemeral`).

## Updates

Core finds, downloads and installs new versions; clients only show `UpdateStatus` and offer "Update now".

`UpdateStatus`: `current_version` (of the running Core), `phase` (`idle`, `checking`, `downloading`, `installing`), `available` (null, or `{version, notes, url, published_at, size}`; `notes` is untrusted Markdown), `progress` (percent while downloading), `error` (why the last check or install did not work; plain words), `blocker` (why this copy cannot update itself; show it instead of "Update now", with the `url` as a link), `last_checked`. Unknown phases count as `idle`. A Core without the methods answers "method not found": show nothing.

- **Checking.** With the setting `check_for_updates` (default true) Core looks shortly after it starts and every six hours. A version found for the first time also produces a `notice` of kind `update_available`. A failed background check is silent; `updates.check` reports it in `error`.
- **"Update now"** calls `updates.install` with the version on screen. -32005 when that is no longer the version on offer, or an install is already running. Phases: `downloading`, then `installing` while the system asks for the owner's password. If the owner cancels or it fails, the phase returns to `idle` with `available` still set and `error` saying why.
- **Restart.** The installer replaces Core, so the connection drops. Agents keep running. After reconnecting, a client compares its own version with `current_version`: if Core is newer, the client's files were replaced too and it must be started again. A client in which the owner pressed "Update now" restarts itself; any other shows "Switchyard was updated to X" with a "Restart Switchyard" button. An unchanged `current_version` after reconnecting means it was not installed.
- **"Later"** hides the message until the client is started again or a newer version appears; Settings still shows it.

## Agent caller restrictions

Each local session has its own socket, mode 0600 in a private directory outside Core's data directory (`$SWITCHYARD_AGENT_SOCKET_DIR`, else `$XDG_RUNTIME_DIR/switchyard-agents` on Linux, `$TMPDIR/switchyard-agents` on macOS). Its path is `SWITCHYARD_SOCKET` in the agent's environment. It serves only `hook.check`, `hook.event`, `creds.aws` and `creds.git`, and only for that session: any other method is -32003, any other `session_id` is -32001. It is closed when the session ends or Core stops and recreated at the same path when Core recovers the session. Remote sessions get a socket of their own too: the Runner opens one per session on its host (`runner.exec` ops `open_agent_socket`/`close_agent_socket`), and it refuses any other method or `session_id`, like the local one. Setting `sandbox_agents` (admin, default true) makes the agent CLI run in its OS sandbox (Claude `sandbox` settings, Codex permission profile) that allows only that socket, hides Core's data, the main socket, the tmux directory and credential locations, and refuses unknown network hosts (`strictAllowlist`; see "Approving a network host").

Agents run as the same user, so they can reach the socket. Hook policy treats `yard` administration commands and direct socket access from an agent as `block`.

## Answering an approval

1. The `PreToolUse` hook calls `hook.check`. For `ask`, Core records a pending Approval, emits `approval_requested` and returns `mode: ask`; the hook tells the CLI to show its own prompt.
2. **Answered through Core** (the app or `yard approve`, whatever `answered_from` says): Core answers the prompt with tmux `send-keys`, but only when all of these hold. The approval is the session's newest pending one (an older one is only recorded, because its prompt is gone). `capture-pane` shows an approval prompt, polled for up to 45 seconds (another PreToolUse hook of the owner can delay the dialog) so an answer given before the CLI has drawn it still works. Borders (any line starting with a run of box characters, including the one that carries the session name), dashed rules and footer hints are ignored when recognising the dialog. The command, path or URL of the approval is on screen as its own line, or as a prefix visibly cut off with an ellipsis; a shorter command that is merely contained in a longer one on screen does not match. If it never appears or stays different, the call fails with -32005, nothing is sent and the approval stays pending so it can be retried. A deny with a note sends the "No" key, then types the note.
3. **Answered in the terminal:** the following `PostToolUse` event resolves the approval as allowed. A `Stop` or `UserPromptSubmit` event with it still pending resolves it as denied.
4. If Core is unreachable the hook answers `deny`. It never fails open.

Decisions and grants:

- `once` allows this one call. `session` allows it for the rest of the session: an exact grant for each part the owner was shown, and nothing else of the same kind. One outside file approved for the session does not open the others. `always` (admin) sets the capability's rule to `allow` in the stored profile; it is refused (-32602) for `local_commands` and for non-approvable capabilities. Both take effect on the next `hook.check`, which reads the profile and approvals fresh. An `ask` floor (for example "command name not statically known") is lifted only by an exact-detail grant; a `block` floor is never lifted.
- Codex hooks cannot ask. `yard hook check --agent codex` turns `ask` into a deny telling the agent to wait and retry, prints nothing for `allow`, and exits 2 on every error. Core still records the approval, types nothing into the terminal while it is pending, and ignores `Stop`/`UserPromptSubmit` for pending approvals (the agent stopped to wait). On `once` Core arms exactly one retry of that call; on any allow decision it types "retry the same call", on deny it types the reason. The armed retry is kept in memory only (so after a Core restart the retry asks again), is bound to the session, capability and exact detail, expires after 10 minutes, and is consumed under a lock so two parallel retries cannot both pass.

## More than one folder

An agent works in its workspace and may need a second repository. The owner opens such a folder for one session; nothing else about the session's limits changes.

- `sessions.create` takes `extra_folders: string[]` (default empty; local sessions only, -32602 on a remote host). `Session.extra_folders` lists the resolved paths (omitted when empty). They are kept across resume, reboot and `sessions.retry`, and end with the session. `Session.other_agents` (omitted when empty; set when the session is created, so it is in the answer of `sessions.create`) names the other running agents that already have this session's folder or one of its opened folders, and `Approval.folder.other_agents` (omitted when empty) names those that have the offered folder. Both only inform the owner; nothing is refused and nothing more is asked. `Session.extra_folder_git` (omitted when empty) records, per folder, the shared git directory it had when it was opened, and `Session.folders_in_agent` the folders the running agent was started with. Each folder must exist, is resolved (links and `..` followed) and compared without regard to letter case.
- `Approval.folder: {path, name, is_repo, dirty}` (omitted when absent) is set by Core from the policy decision, never from the text of a command, when the only thing asked is writing outside the workspace of a local session: the git repository that contains the path, else the nearest folder that exists. `dirty` means the repository has uncommitted changes. It is absent for a compound command with other gated parts (also a second outside file), for a place that may never be opened, on a remote host, and when the profile does not let the capability be approved.
- `approvals.decide` takes `open_folder: bool` (default false). Only with `decision: session` and an approval that has `folder`, else -32602. Core checks the folder again (-32602 if it may not be opened, -32005 if it now leads somewhere else, or the session is not running, or its plan is not approved), adds it to `extra_folders`, records the decision, restarts the agent with its conversation (as for a network host) and types "The approval was granted: <folder> is now open for writing in this session. Retry the same call now." The dialog that was pending dies with the old terminal and is never answered on screen; other pending approvals of the session are closed as denied, like on any restart. A folder that is already open is not restarted for again: a second decision for it while a restart runs is left to that restart; otherwise the agent is told to go on (after a restart first, if its sandbox does not hold the folder yet, which is also what happens when Core starts and finds such a session). A Claude dialog for a folder the agent already holds is answered on screen like any other. Without `open_folder` a decision means what it always did: exactly that file.
- **Never openable** (no `folder`; -32602 in `extra_folders`): `/`, the home folder and everything above it; system folders (`/etc`, `/usr`, `/System`, `/Library`, `/Applications`, `/opt`, ...); the shared temporary folders themselves (`/tmp`, `/var/folders`, ...); anything that is, holds or lies inside `~/.claude`, `~/.codex`, `~/.agents`, `~/.ssh`, `~/.aws` and the other credential places, Core's data, sockets and agent-socket directory, the real targets of links in `~/.claude` and `~/.codex`, the folders the owner's Claude settings already open for writing, the session's own workspace (inside it or holding it), and every other checkout of the session's own repository (the main one, other worktrees). Also never openable: any hidden folder directly in the home folder and everything in it (`~/.config`, `~/.local`, `~/.cargo`, `~/.oh-my-zsh`, `~/.vscode`, a dotfiles repository...), `~/Library` (LaunchAgents and the rest), `~/bin`, `~/Applications` and `~/go/bin`: programs run code from there at login or from the search path. A repository in such a place cannot be opened; a single file there is still decided like any outside file. A folder that is not a checkout itself and has a repository below it (a `projects` folder) is neither offered nor accepted: the search looks through at most 2000 folders, 8 levels deep, and a limit reached or something unreadable counts as "there is one". Another session's workspace, whether its agent runs or has ended, is an openable folder like any other (a running agent there is only named in `other_agents`); scratch folders and worktrees Switchyard made outside its data folder are too. Places are compared by the names the disk keeps (letter case and Unicode form as stored), links followed. The folder's real path is compared with these as written and as resolved. The check runs again when the approval is decided, at every launch and resume, and at every `hook.check`: a folder that has since become a link elsewhere, vanished or is no longer allowed is not opened (the repository search below runs when a folder is opened and at launch, not at every `hook.check`), and the session's `known_gaps` says so ("The folder ... was opened for this session but is closed now: ...").
- What opening means: the hook treats the folder like the workspace for writes, with the same guards (`.git` internals ask; `.claude`, `.codex`, `.switchyard`, `.mcp.json` and the link targets are blocked); both generated sandboxes list exactly that folder (see docs/sandbox.md). Pushing from it still asks (the session owns no branch there); force pushes and protected branches are unchanged. Claude's Write, Edit, MultiEdit and NotebookEdit are decided there exactly as in the workspace: the hook answers allow for a path in an opened folder (Claude refuses such a write by default and accepts it from the hook's answer; checked headless with Claude Code 2.1.355, not in interactive mode), and nothing static is added to Claude's settings, so every call is re-checked.
- In an opened folder these ask every time: a decision for the session or for good does not cover them, only the owner's answer to that one call: `rm -r` of the folder or of what lies directly in it, `git reset --hard`, `checkout` or `restore` that drops changes, `switch --discard-changes`, `clean` (not `-n`), `branch -D`, `stash drop` and `clear`, `rebase`, `commit --amend`, `update-ref -d`, `reflog expire`/`delete`, `filter-branch`. In the session's own workspace nothing changes. `gh` commands that write (a pull request, issue, release, or `api` with a method other than GET or with fields) ask when they run anywhere but in the session's own checkout, since gh acts on the repository of the folder it runs in.
- Plan gate: nothing is written anywhere before the plan is approved, extra folders included (Claude: the hook; Codex: its read-only profile carries no folder until the plan is approved).
- The first prompt names the extra folders, says other folders can be asked for (one question per folder and session), and to make a branch before changing another repository.
- The agent's socket serves only the four hook and credential methods, so an agent can neither decide an approval nor open a folder; `yard` inside a session talks to that socket.
- `sessions.diff`, finish and discard stay about the main workspace. Discard never touches an extra folder.

## Plan first

When a session starts with plan-first (the request, else the setting for sourced or blank sessions) it is `planning`. Claude's own plan mode is not used, because its exit prompt has several "Yes" options that cannot be answered reliably. Instead the prompt tells the agent to investigate read-only and reply with the full plan as its final message. While `planning`, Core's `hook.check` blocks every Claude tool except `Read`, `Glob`, `Grep`, `LS`, `NotebookRead`, `TodoWrite`, `WebSearch` and `WebFetch`. When the agent stops (`Stop` event, whose payload has `last_assistant_message` or a `transcript_path`; otherwise the terminal tail) Core stores the plan as a `plan` Note and the session becomes `waiting_on_me`/`plan_ready`. `sessions.approve_plan` types an approval line and resumes (`running`); `sessions.request_plan_changes` types `Revise the plan: <note>` (newlines become spaces) and returns to `planning`. Codex has a real gate: while the plan is unapproved its generated profile extends the built-in `:read-only` (nothing in the workspace or the repository's git data can be written), also after a reboot or resume. `sessions.approve_plan` writes the normal profile, restarts Codex with its conversation (`resume`) and then types the approval.

## Credentials

Per-session files are written outside the worktree, in Core's data directory (`<data>/sessions/<id>/.switchyard/`, or `~/.local/share/switchyard/sessions/<id>/.switchyard/` on a remote host): the Claude settings (passed with `--settings`), the Codex profile (`CODEX_HOME` points there, with a link to the user's `auth.json`) and `aws-config`. The agent environment has `SWITCHYARD_SOCKET`, `AWS_CONFIG_FILE`, `AWS_SHARED_CREDENTIALS_FILE=/dev/null`, `AWS_PROFILE`, `AWS_EC2_METADATA_DISABLED`, `GIT_TERMINAL_PROMPT=0` and a git credential helper for `git:<host>` bindings. tmux starts from a scrubbed environment, so `AWS_*` and personal tokens in Core's environment never reach the agent. Only bindings with `visibility: env_visible` are injected as variables.

`creds.aws` and `creds.git` fail unless the session is live (-32004 otherwise), the binding is in the session's policy `credential_bindings` (-32003 otherwise) and `use_credential_helpers` is `allow` after the session's overrides (-32003). A binding named `git:<host>` grants the git helper for that host (username `x-access-token`). An expired AWS SSO login is -32004, the session becomes `waiting_on_me`/`credentials_unavailable` and a `sso_login_needed` notice is emitted.

## Environment and tools

| Variable | Meaning |
|---|---|
| `SWITCHYARD_SOCKET` | Core socket |
| `SWITCHYARD_DATA_DIR` | Core data directory (database, per-session files) |
| `SWITCHYARD_TMUX_SERVER` | tmux server name (`-L`), default `switchyard` |
| `SWITCHYARD_CLAUDE`, `SWITCHYARD_CODEX` | agent executables (for tests) |
| `SWITCHYARD_RUNNER_DIR` | on a remote host, the Runner's socket directory; on the Mac or Linux client running `yard host add`, where to look first for `switchyard-runner-linux-{amd64,arm64}` (then `../Resources/runner/` beside `yard`, then `/usr/lib/switchyard/runner/`) |
| `SWITCHYARD_SSH`, `SWITCHYARD_SCP` | override the ssh and scp programs `yard host add` runs |

Core and `yard` look for `tmux`, `yard` and `ssh` next to their own executable first (`Switchyard.app/Contents/Helpers`, `/usr/lib/switchyard`), then in the absolute entries of `PATH`.

`yard host add <name> <user@host>` checks the host over ssh (`BatchMode=yes`, `StrictHostKeyChecking=yes`, never relaxed), requires Linux with `tmux` and `git`, copies the matching Runner to `~/.local/bin/switchyard-runner`, links `~/.local/bin/yard` to it (the Runner binary is multi-call: invoked as `yard` it is the CLI, so remote agents call hooks through it), installs and starts the systemd user unit `switchyard-runner.service`, and only then registers the host with Core. `--no-install` only registers. `yard connector set <name>` reads a token from a no-echo prompt (or one line of stdin when piped), unlocks and calls `connectors.set_token`; `yard connector list` shows which are set.

### Finding the agent programs

Core is started by launchd or systemd with a short `PATH`, so it asks the owner's shell (`$SHELL`, as an interactive login shell, 5 seconds at most) for the real one. `claude` and `codex` are looked up there, then in Core's own `PATH`, `~/.local/bin` and `~/bin`. Every agent, and the CLIs behind `extensions.*`, get that same `PATH`. The answer is kept; a program that is missing makes Core ask again. A remote host does the same for itself.

The settings `claude_path` and `codex_path` (strings, default empty: automatic) name a program on this computer and always win. `~/` is allowed. `settings.save` refuses a new value that is not a full path to an executable file (-32602, the message says why). If a set path stops working later, the agent becomes `failed` with a reason that names the setting; no other copy is started instead.

`agents.programs` returns for each agent `{agent, source: "setting" | "found" | "missing", path: string | null, problem: string | null}`. `path` is the full path in use. With `source: "setting"` and a `problem`, the set path no longer works. The call can take a few seconds the first time.

## Usage history

`usage.history {days}` covers the last `days` local calendar days, today included:

```json
{"from":"2026-11-23","to":"2026-12-22","times_since":"2026-12-22T08:00:00Z",
 "entries":[{"day":"2026-12-22","session_id":"s1","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":2,"cache_read_tokens":3,"cache_write_tokens":4,"estimated_cost_usd":0.5,"unpriced_models":[]}}],
 "sessions":[{"id":"s1","name":"Move dev Mongo","agent":"claude","repo":"infra","state":"running","created_at":"...","ended_at":null,
              "worked_seconds":5400,"waited_seconds":600,"approvals_allowed":3,"approvals_denied":1,"pull_request":true}]}
```

- Days are local calendar days of the computer Core runs on (midnight to midnight, daylight saving respected); `usage.summary` and `usage.history` cut them the same way, and so do the times below. Days of a session whose transcript no longer exists keep the figures recorded earlier, which were cut at UTC midnight.
- `model` is null for days recorded before Core kept the model. A log that names no model is reported as `<unknown>`. A day and session has either entries with a model or one without, never both, so entries can be summed.
- `sessions` lists every session with an entry in the period or active in it. A session that was discarded keeps its name, agent and repository here (`state` is null only when the session row was deleted).
- A session deleted before Core kept history (an upgrade from v0.1.0) has usage but no record of its own. It is still listed, with only what is known: `name`, `agent` and `created_at` are null (the tool is given only when a recorded model names it), as are `repo`, `state`, `ended_at`, `worked_seconds` and `waited_seconds`; `pull_request` is false. Clients show "Not available" for the null fields and place the session by its entries.
- `worked_seconds` (preparing, planning, running) and `waited_seconds` (waiting on me) count only time inside the period. They are null when no state change was recorded for the session. `times_since` is when recording began: figures do not cover earlier time.
- `pull_request` is true when Switchyard recorded a pull request for the session; a pull request the agent opened without Switchyard is not known and shows as false.
- `repo` is the last path component of the repository, null for scratch folders.

## Machine

Core samples this computer every 10 seconds and keeps the last hour in full and the last 24 hours as one-minute averages, in memory only (a restart of Core starts over).

```json
{"cores":12,"memory_total_bytes":38654705664,"disk_free_bytes":212000000000,"interval_seconds":10,
 "history":[{"at":"...","total":{"cpu_percent":47.0,"memory_bytes":1,"disk_bytes_per_second":2.0,"network_bytes_per_second":3.0},
             "sessions":{"s1":{"cpu_percent":27.0,"memory_bytes":1,"disk_bytes_per_second":2.0,"network_bytes_per_second":1.0}}}],
 "sessions":[{"session_id":"s1","processes":[{"name":"cargo","count":2,"cpu_percent":17.0,"memory_bytes":1}],"process_count":9,"folder_bytes":1900000000}],
 "today":{"busiest_at":"...","busiest_cpu_percent":88.0,"peak_memory_bytes":1,"agents_written_bytes":1,"since":"..."}}
```

- `cpu_percent` is a share of the whole computer (0 to 100), never of one core. `disk_bytes_per_second` is reads and writes together. The newest entry of `history` is "now"; it is empty until the first sample.
- A session's load is its tmux pane process and everything below it. Only sessions on this computer are included.
- **A null figure means the system does not tell** (for example a process that hides its counters). Clients show "Not available" for it; they never estimate it. Per-session network traffic comes from `/usr/bin/nettop` on macOS and from the TCP counters of the session's own sockets on Linux, so on Linux it leaves out UDP (QUIC). Processes are read every 2 seconds and added up into the 10-second point, so a burst of work (cargo, rg, a test run) is counted in full for processor time and, when a reading saw it, for memory, disk and network and for the `processes` list of that point. What is still missed: disk and network traffic of processes that live shorter than about 2 seconds, and the network traffic of a process that ends before `nettop` reports it (macOS). Their processor time is not missed: it is counted through the parent that collected them. A session's `memory_bytes` in a point is the mean of those readings, so it matches the averaged `cpu_percent`. A sleep of the computer leaves a gap in `history` instead of a point.
- `processes` are grouped by name, the heaviest first, at most 8. `folder_bytes` is measured in the background at most every 10 minutes and is null until then.
- There is no event for new samples. Clients poll every 10 seconds, only while the screen is visible.

## Files of the AI tools

The owner's global Claude Code and Codex files, for viewing and editing. `ToolFile` is `{id, agent, kind: "instructions"|"agent"|"command"|"settings", name, path, exists, modified_at, size, problem}`.

- The set is fixed by Core; a client sends an `id` from the list, never a path: `~/.claude/{CLAUDE.md,settings.json,agents/*.md,commands/*.md}` and `~/.codex/{AGENTS.md,config.toml}`. `CLAUDE.md`, `AGENTS.md`, `settings.json` and `config.toml` are listed even when missing (`exists: false`, `revision` null); saving creates them.
- Ids are `claude/CLAUDE.md`, `claude/settings.json`, `codex/AGENTS.md`, `codex/config.toml`, `claude/agents/<name>.md`, `claude/commands/<name>.md` and `claude/commands/<namespace>/<name>.md` (one level, as Claude Code names `/namespace:name`). `name` is the file name for the fixed files and `<name>` or `<namespace>/<name>` (no `.md`) for the others. Only the four fixed files can be created; an unknown id is -32001. Reading or saving a file that has a `problem` is -32602 with that text.
- A symlink is followed when its target is a regular file of the same user; `path` is then the target, and saving writes there and keeps the link. Anything else unreadable (not UTF-8, larger than 1 MiB, another owner) is listed with `problem` in the owner's words and cannot be read or saved.
- `revision` identifies the content that was read. Saving compares it with the file on disk, so an edit made elsewhere is never overwritten. The write is atomic and keeps the file's mode. The previous content is kept in Core's data directory (`tool-files-backup`, mode 0700, the last 10 per file).
- `settings.json` must parse as a JSON object (an array or a bare value is refused) and `config.toml` as TOML; otherwise nothing is written and the message names the line or the problem. A refused save never leaves a new empty `~/.claude` or `~/.codex`.
- One request line may be up to 8 MiB on the owner's socket (a 1 MiB file with every character escaped); agent sockets and Runner links stay at 1 MiB.
- These files can hold secrets: content is never logged and never put in an event. The per-agent sockets do not serve these methods.

## Skills and plugins

Core uses each CLI's own plugin commands, so changes also apply outside Switchyard. Running agents pick them up after a restart. Hooks and MCP servers in a plugin run outside the agent's sandbox with the owner's access, so clients show `runs_code` before an install or enable is confirmed.

`AvailablePlugin.runs_code` is the same warning before install: `null` means it can't be told (only a catalog entry exists, and a plugin can contain undeclared hooks), `[]` means the plugin's files are present locally and were checked and nothing runs code, otherwise the parts found or declared (`hooks`, `mcp_servers`, `lsp_servers`, `executables`, `apps`). Clients treat `null` as unknown, not as safe.

Both CLIs are asked at the same time, for `extensions.available` and `marketplaces.list` as well. If `codex plugin list` fails or does not answer within about 5 seconds, Core reads Codex's installed plugins from its settings and plugin folders instead (name, marketplace, version if known, enabled, skills, `runs_code`), and does not ask the CLI again for ten minutes; a change through Core (install, remove, update, marketplace) makes it ask again. For `extensions.available` and `marketplaces.list` a Codex that does not answer (or is remembered as not answering) only adds a warning; Claude Code's part is returned. A skills folder that holds no `SKILL.md` but has skills up to two levels below it (such as `~/.claude/skills/synced`, managed by Claude desktop) is listed through those skills, which cannot be removed or changed here. Skills of a plugin are read from `skills/` and from the folders its manifest names in `skills`.

`extensions.list` still returns only the array. `extensions.warnings` (no params, not admin) returns `string[]`: the plain-language warnings of the most recent `extensions.list`, `extensions.available` or `marketplaces.list`, empty when everything was read, for example `"Codex did not answer, so its plugins were read from its settings. Something may be out of date."` or `"Claude Code could not be asked, so its plugins are missing (...)."`. Clients show them next to the list.

## Agents keep their state

Agents run in tmux, so closing a client never affects them. When tmux itself is gone (reboot, crash, logout), Core resumes each unfinished agent in the same workspace, with the same policy and the same conversation. A resumed agent waits for input; it does not continue on its own. Pending approvals from before the interruption are closed as denied, because the prompt no longer exists. An agent becomes `failed` only if it can't be resumed, and `sessions.retry` tries again.

Resume never silently starts over. The conversation is the CLI's own (`Session.conversation_id`: Claude's session id; Codex's id is captured from its first hook payload). If looking for it fails (for example the host is unreachable) the session keeps its state, Core tries again and a notice says why. If the agent has produced hook events (`Session.agent_started`) but its conversation is gone, or a plan is waiting for approval and the conversation is gone, the session becomes `failed` with a reason and the owner chooses: `sessions.retry {id, start_over: true}` runs the original prompt again in a fresh agent. A fresh agent starts by itself only when the agent never produced anything.

## Repository hooks and sandbox gaps

Claude Code loads a repository's own hooks from `.claude/settings.json` and `.claude/settings.local.json`; they run outside the policy and the sandbox. Repository MCP servers do not load (Core passes `--strict-mcp-config`), so they are not listed.

New `Session` fields (all additive, omitted when empty or false):

| Field | Meaning |
| --- | --- |
| `known_gaps: string[]` | What the sandbox of this agent on this platform does not cover, in the owner's words. Before a session exists: `policies.known_gaps {agent, host?}`. |
| `outside_policy: string[]` | Repository hooks that run outside the policy, such as `repository hook Stop (.claude/settings.json)`. |
| `uses_lfs: bool` | The repository uses Git LFS: files arrive as pointer files, because no filter runs. |
| `needs_project_consent: bool` | The session failed only because the repository's hooks are not accepted (or changed since). `outside_policy` lists them. |
| `conversation_id: string` | The agent CLI's conversation, used to resume. |
| `agent_started: bool` | The agent has produced a hook event. |

`sessions.create` accepts `trust_project_hooks` (accept the hooks as they are now) and `isolate_project` (Claude loads no project settings, CLAUDE.md or skills, so hooks cannot run). Without either, a repository with hooks ends `failed` with `needs_project_consent`. `sessions.retry` accepts the same two fields; the answer is stored for later resumes and the session's workspace is reused. Consent covers exactly the hook definitions that were shown: on every later launch or resume Core compares them, and asks again (`needs_project_consent`) if an agent or anyone changed them.

Clients save their own view state: selected agent, tab per agent, filters, sidebar and window size.

## Codex network approvals

Codex's own network proxy refuses a host that is not in the profile it was started with, whatever the hook said. When a Codex network approval is decided, Core adds exactly the approved host to that session's profile and restarts Codex with its conversation (`resume`), then tells it to retry. `once`: the host closes again (second restart) when the turn ends and the approved call is no longer armed; `session`: it stays until the session ends; `always`: it joins the policy's `network_allowlist` (the rule itself stays `ask`). A Codex call that asks to leave the sandbox (`sandbox_permissions: "require_escalated"`) is blocked outright with its own wording; it is never approvable. Claude: its sandbox allowlist is not changed by an approval; with the policy not blocking the capability, Claude's own sandbox asks about an unknown host itself (not verified live).

## Folder trust

Both agents ask "trust this folder?" in every folder they have not met. A session only reaches that point after the owner chose the folder and, for a repository with project config, accepted it (`needs_project_consent`). Claude: Core answers the dialog with "Yes, I trust this folder" only when the screen is exactly that dialog and names exactly the session's folder; `~/.claude.json` is never edited. Codex: Core writes `[projects."<folder>"] trust_level = "trusted"` into the generated profile at every launch (Codex saves its own answer in that file, which Core rewrites on resume). For Codex the consent also covers `.codex/config.toml`, `.codex/hooks.json` and `.codex/rules/*`, because trusting the folder lets them run. Nothing is ever typed into a screen that shows a trust dialog (a typed line once made Codex quit).

## Approving a network host

The hook is not the agent's network proxy. Claude's sandbox proxy and Codex's proxy both refuse a host that is not in the settings/profile the agent was started with, however the hook answered. So approving a `network_outside_allowlist` approval (any decision but deny) records the decision, adds exactly the approved host(s) to the session's own settings/profile, restarts the agent with its conversation (`--resume`/`resume`), waits for its input box, and types "The approval was granted. Retry the same call now." The dialog that was pending dies with the old terminal and is never answered on screen. The owner sees a `warning` on the approval: it opens the host for everything the agent runs in that period, scripts included.

- `once`: the host closes again (second restart) after the turn ends (`Stop`) when the approved call is no longer armed (used up or expired). The restart never cuts a hook off: Core waits until the Stop hook has returned and the agent is idle at an empty input box (decided from a styled capture: dim text is a placeholder, not the owner's). If the owner has unsent text in the box for `close_idle_limit` (60 s) the host is closed anyway and the text is typed back into the box. If a new turn starts first (`UserPromptSubmit`) while a spent host is open, calls to that host are refused from then on and, once the hook has returned, the agent restarts with the host closed and the submitted prompt typed again. During the turn in which the host was approved any command can reach it, including ones the hook cannot see; commands the hook sees still go through policy. Claude sessions run with `promptSuggestionEnabled: false` so the box is empty or the owner's.
- `session`: the host stays until the session ends.
- `always`: the host joins the policy's `network_allowlist`; the rule itself stays `ask`.
- Claude's sandbox always sets `strictAllowlist`, so unknown hosts are refused outright and Claude's own non-modal "Allow <host> in the sandbox?" box (whose answer would bypass Switchyard's record) is not offered, also for hosts a script contacts.
- A Codex call that asks to leave the sandbox (`sandbox_permissions: "require_escalated"`) is blocked with its own message and is never approvable.

## Plan gate, project consent, hosts and AWS (security findings)

- **Plan gate.** `Session.plan_first` and `Session.plan_approved` (both omitted when false). `plan_approved` is set only by `sessions.approve_plan`. A plan-first session without it is gated in every state: the hook refuses everything but read-only tools, Codex runs with its `:read-only` profile (also after a host approval, a retry, a resume, a reboot), an answered approval returns it to `planning`, and `sessions.retry` (with or without `start_over`) keeps the plan prompt. Sessions stored before these fields existed count as not approved while they are `planning` or have a plan waiting.
- **Project consent.** `outside_policy` lists the entries as the scan gives them (hooks, then risky settings such as `statusLine = {...}`, values in full). `Session.unreviewable_files` (omitted when empty) lists files that cannot be shown (symlink, too large, not parseable, too many rules) with the reason: the session is refused, `needs_project_consent` is true, trust is never accepted (`sessions.retry` with `trust_project_hooks` answers -32005 conflict) and only `isolate_project` (Claude: `--setting-sources user` plus `--strict-mcp-config`, so project and local settings, CLAUDE.md, skills and `.mcp.json` are ignored) or discarding is offered. Codex has no isolation switch.
- **Hosts.** The host an approval opens is data from the policy decision (`Approval.host`, `GatedPart.host`), never parsed from the command text. Only Bash-style tools carry one: a WebFetch approval opens nothing, is answered on screen, and its `warning` says only this fetch is allowed. "Allow for this session" of a network call covers exactly that call (host and tool). A `once` host closes: after the turn (see above), at the grant's expiry (`once_retry_ttl`, a timer) even if the agent never retried, and on any resume that is not the deliberate restart of an approval (reboot, crash, retry), and a live agent found at Core start. When Core cannot answer a dialog (`DetailMismatch`, `NoPrompt`) the error tells the owner to answer in the terminal.
- **AWS.** At launch and resume the profile's `aws_regions` are united with the `aws_region` of the `aws_role` bindings it uses; only then are `sts`, `iam` and `*.<region>.amazonaws.com` opened. A git or keychain binding opens no AWS host.
- **Folders the owner opened.** At every launch and resume Core reads `~/.claude/settings.json`, `~/.claude/settings.local.json` and, unless the session is isolated, the project's `.claude/settings.json` and `settings.local.json` on the session's host (through the Runner for a remote host; a symlink is never followed) and passes the folders they open for writing (`permissions.additionalDirectories`, `permissions.allow` entries `Edit(<dir>/**)`, `Write(<dir>/**)`, `sandbox.filesystem.allowWrite`; `~`, `//abs` and relative forms expanded as Claude does) to the sandbox as write-protected. A file that cannot be read or parsed does not stop the agent; it appears in the session's `known_gaps`.

## Removing sessions

`sessions.finish` and `sessions.discard` end a session (`done`); the session stays on the list until the owner removes it with `sessions.remove`. The call answers for every id: `removed` are gone, `kept` stay with a `reason` in plain words (a client may show it as it is).

- Only `done` or `failed` sessions are removed. Anything else, and an unknown id, is kept with a reason. Repeated ids count once.
- Nothing of the owner's work is touched: no worktree, branch, folder or scratch folder is deleted or changed. A folder that still exists is not an error; the client says that it stays, and where (`path` of the session it already has). Deleting files remains the job of `sessions.finish` and `sessions.discard`.
- Nothing that runs is stopped: a session whose agent process is still alive (for example a `failed` one) is kept, with the reason. On a remote host that cannot be asked, the session is kept too.
- Core's own files of the session are deleted: its private directory (settings, scrollback, approvals, the agent's own Codex home), its agent socket and its stored request. Before that, the last of its usage is read.
- The usage history stays complete: every figure of `usage.history` and `usage.summary` is the same before and after. Only `state` of the session in `UsageHistory.sessions` becomes null, as for a discarded one. Undecided approvals of the session are dropped; decided ones stay for the history.
- An inbox item linked to the session is unlinked (`session_id` null), so it can be sent again; `inbox_changed` is sent.
- Subscribers receive `{"type":"session_removed","data":{"id"}}` for each removed session. The session does not come back after a Core restart or a reconnect (clients re-list). A client that gets -32601 talks to an older Core: it hides the feature.
