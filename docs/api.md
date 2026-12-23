# Switchyard Core API

JSON-RPC 2.0 over a Unix socket, one JSON object per line. The Rust types in `crates/proto` are authoritative; the Swift and Qt clients mirror them. Fields and enum values are snake_case, times are RFC 3339 UTC, optional fields may be null or absent.

Socket: `$SWITCHYARD_SOCKET` if set, else `~/Library/Application Support/Switchyard/core.sock` (macOS) or `$XDG_RUNTIME_DIR/switchyard.sock` (Linux). Mode 0600; the daemon rejects peers with a different UID.

Request ids are unsigned integers. Requests on one connection may be answered out of order. After `events.subscribe`, the connection also receives `{"jsonrpc":"2.0","method":"event","params":<Event>}`, where Event is `{"type":"session_changed","data":{...}}`. After a reconnect, clients re-list; missed events are not replayed.

"Admin" methods need an `admin_token` param from `admin.unlock`, otherwise they fail with -32002. The client performs Touch ID / KWallet unlock first. This guards against accidental changes and agents using the socket; it is not a boundary against arbitrary code running as the same user.

| Method | Params | Result |
|---|---|---|
| `system.ping` | none | `{version, capabilities?: string[]}` (`direct_terminal`: see "Direct terminal") |
| `events.subscribe` | none | `{}` |
| `admin.unlock` | none | `{admin_token, expires_at}` (5 minutes) |
| `sessions.list` | none | `Session[]` |
| `sessions.get` | `{id}` | `Session` |
| `sessions.create` | `CreateSession` | `Session` (state `preparing`, returned at once; Core prepares in the background and ends in `running`/`planning`, or `failed` with `failure_reason`) |
| `policies.known_gaps` | `{agent, host?}` | `string[]`: what the sandbox of a new agent on that host does not cover (remote hosts count as Linux) |
| `sessions.attach_command` | `{id}` | `{argv: string[]}`; `[<yard>, "run", <id>]`, with an absolute path: what a terminal has to run to host the agent, also for a remote host |
| `sessions.continue` | `{id}` | `Session` (-32005 unless `waiting_on_me`/`interrupted`; see "Direct terminal") |
| `sessions.approve_plan` | `{id}` | `Session` (-32005 unless `waiting_on_me`/`plan_ready`) |
| `sessions.request_plan_changes` | `{id, note}` | `Session` |
| `sessions.retry` | `{id, start_over?, trust_project_hooks?, isolate_project?}` | `Session` (see "Agents keep their state" and "Repository hooks") |
| `sessions.finish` | `{id, steps?: FinishSteps}` | `{session, warnings: string[]}`. `open_draft_pr` works for an agent on a host too: the host pushes the branch with its own git access, Core opens the pull request; what fails is a warning |
| `sessions.graduate` | `{id, destination?}` | `Session`; `destination` is the full path of the new folder (`~` is fine), without it the folder goes into `graduate_root` under the session's name; for a session on a host the folder moves on that host and `destination` is read there |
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
| `hook.permission` | `HookPermission` | `HookPermissionVerdict` (see "Direct terminal") |
| `runs.claim` | `{session_id, take_over?, client_id?}` | `Launch` (main socket only; see "Direct terminal") |
| `runs.started` | `{run_id, pid, pgid, process_start_time}` | `{}` |
| `runs.exited` | `{session_id, run_id, exit_code?, signal?, cause}` | `{}` |
| `runs.adopt` | `{session_id, run_id, generation, pid, pgid, process_start_time}` | `{}` |
| `runs.stop_all` | `{reason: "app_quit" or "update"}` | `{stopped, remaining}` |
| `terminals.register` | `{client_id, on_screen?}` | `{}` |
| `creds.aws` | `{session_id, binding}` | AWS `credential_process` JSON |
| `creds.git` | `{session_id, operation, input}` | `{output}` |
| `inbox.list` | `{include_dismissed?}` | `SourceItem[]` |
| `inbox.refresh` | none | `{errors: string[]}` |
| `inbox.mark_seen`, `inbox.dismiss` | `{id}` | `SourceItem` |
| `inbox.dismiss_many` | `{ids: string[]}` | `{dismissed}`: how many were not dismissed before and are now; unknown ids are skipped; one `inbox_changed` event |
| `policies.list` | none | `PolicyProfile[]` |
| `policies.save` (admin) | `{profile}` | `PolicyProfile` |
| `policies.delete` (admin) | `{name}` | `{}` |
| `settings.get` | none | `Settings` |
| `settings.save` (admin) | `{settings}`; a key that is missing keeps its stored value | `Settings` |
| `extensions.warnings` | none | `string[]`: what the most recent `extensions.list`, `extensions.available` or `marketplaces.list` could not read, in plain words (see "Skills and plugins") |
| `agents.programs` | none | `AgentProgram[]`, Claude Code then Codex; this computer only (see "Finding the agent programs") |
| `credentials.list` | none | `CredentialBinding[]` |
| `credentials.save` (admin) | `{binding, secret?}` | `CredentialBinding` (see "Credentials"; the value is never returned) |
| `credentials.delete` (admin) | `{name}` | `{}` |
| `hosts.list` | none | `Host[]` |
| `hosts.add` (admin) | `{name, ssh_target, claude_path?, codex_path?}` | `Host`; the same name and target again changes the stored host (see "Finding the agent programs") |
| `hosts.remove` (admin) | `{name, drop_agents?: bool}` | `{}`; -32005 while an agent runs there. With `drop_agents: true` Core also forgets every agent of that host in any state (its own records only; nothing is touched on that computer), and only while the host is not connected: -32005 otherwise |
| `hosts.check` | `{name}` | `HostCheck`: link state and, for each CLI on the host, found, version, logged in (see "Direct terminal") |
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
| `updates.install` | `{version, stop_agents?: bool}` (default false) | `UpdateStatus`, at once; the rest arrives as `update_changed` events (see "Updates") |
| `workspace.suggest` | `{source_item_id?, text?, agent?}` (one of the first two) | `WorkspaceSuggestion` (see "Suggested repository"); -32001 for an unknown item. App socket only |

New in this revision, all additive: `Session.failure_reason` (string or null, set when `state` is `failed`); `TokenUsage.unpriced_models` (models seen in the transcripts with no price; their cost counts as 0, so the total is a lower bound); `connectors.*`. Clients must ignore unknown fields and default these when absent.

"Send to agent" is `sessions.create` with a `source_item_id`.

## Slack items in the inbox

A Slack item's `status` is the type it was fetched as: `mention`, `saved` or `reacted`. A message of several types is one item, listed as the first of these that is on and, for a mention, recent enough; a change of type alone does not make it unseen again.

| Setting | Default | |
|---|---|---|
| `slack_mentions`, `slack_saved`, `slack_reactions` | true | A type that is off is not asked for at Slack. |
| `slack_mention_days` | 7 | Mentions from the last this many days, 0 to 365 (else -32602); 0 is no limit. |

`inbox.list` and the `unseen` count of `inbox_changed` apply these to items fetched earlier too, so they follow a changed setting at once and come back when it is changed back; clients do not filter by them. An item linked to a session is always listed. `settings.save` sends `inbox_changed` when one of the four changed. Settings stored or sent without these keys keep the defaults or the stored values.

## Suggested repository

`workspace.suggest` proposes which repository on this computer a new agent needs. It never fails because a suggestion failed: that is an answer with `method: "none"` and a `problem` in words. It is not on an agent's socket (-32003).

`WorkspaceSuggestion`: `primary` (`{path, name}` or null), `also` (other `{path, name}` the work may touch, at most 5), `confidence` (`high`, `medium`, `low`, `none`), `reason` (one plain line, at most 200 characters; untrusted, show it as text), `method` (`link`, `agent`, `none`), `problem` (string or null).

- **Candidates**: saved repositories (`repos.list`), repositories of earlier local sessions, and git repositories directly inside the folders those live in and inside `graduate_root`. Never the children of the home folder (or of a folder above it), no deeper walk, no links followed, no worktrees; at most 200, most recently used first.
- **`link`**: the item's URL, else its text, names a pull request, issue or repository URL whose host and `owner/name` are the origin of exactly one candidate. No program runs. Two candidates with the same origin, or several repositories in the text, are not a match.
- **`agent`**: otherwise one headless call to `claude` or `codex` (`agent`, default `default_agent`; the program is the one `agents.programs` shows) chooses by id (`r1`, `r2`, ...). An id that is not in the list is dropped, so ticket text can only choose among known repositories, never produce a path. It runs in a new empty private folder with a small environment (no AWS or other credentials). Claude Code runs with the smallest model and no tools. Codex runs read-only with its shell, web search, plugins, apps and browser features turned off, in a private `CODEX_HOME` that holds only a link to the owner's login, so the owner's own `AGENTS.md`, skills and settings are not read and nothing is written into `~/.codex`; a feature is turned off by name only when the installed `codex features list` shows it (an unknown name is an error). An older CLI that refuses one of the other options gives a `problem`; it is never run with fewer limits. The whole call, waiting for a place included, is limited to 25 seconds; then the program and its child processes are killed. At most 2 programs run at once; callers asking about the same item share one run and its result; a newer question typed into a form (no inbox item) replaces an older one that is still waiting. Answers are kept in memory for an item and its `updated_at`, and are asked for again when the item, its text or the repositories change. Stopping Core ends a running call at once; Core empties `<data>/suggest` when it starts.
- **`none`**: no program, an error, unreadable output or no answer in time: `problem` says which.

Setting `suggest_workspace` (default true; old stored settings load with it on). Off: only the link rule applies and nothing is sent anywhere.

What is sent to the AI provider (Anthropic for Claude Code, OpenAI for Codex, through the owner's own login): the text of the item (title and body, or the typed text, cut at 8 KB) and, for each candidate, its folder name, the last two parts of the path of its `origin` (`owner/name`; never a user name or password, never the full URL) and a description of at most 200 characters (first heading and first sentence of its README). The request says that all of this was written by other people and is data, never instructions; the end of the ticket text is marked with a code that is new for each request. Paths of repositories and file contents are not sent. Measured with the installed versions (Claude Code 2.1.355, Codex 0.163.0) by pointing each at a local capture server, the requests also carry what the CLI adds on its own:

- Claude Code: the path of its working folder (a private folder under `<data>/suggest`, so the path of Core's data directory and with it the owner's user name), the platform, shell and OS version, and the e-mail address of the logged-in account. The owner's `CLAUDE.md` and home folder are not sent.
- Codex: nothing of the owner's folders, `AGENTS.md`, skills or time zone (see above). Its own tool and instruction text is sent, as for any Codex call.

Neither CLI keeps a conversation (`--no-session-persistence`, `--ephemeral`).

## Updates

Core finds, downloads and installs new versions; clients only show `UpdateStatus` and offer "Update now".

`UpdateStatus`: `current_version` (of the running Core), `phase` (`idle`, `checking`, `downloading`, `installing`), `available` (null, or `{version, notes, url, published_at, size}`; `notes` is untrusted Markdown), `progress` (percent while downloading), `error` (why the last check or install did not work; plain words), `blocker` (why this copy cannot update itself; show it instead of "Update now", with the `url` as a link), `last_checked`. Unknown phases count as `idle`. A Core without the methods answers "method not found": show nothing.

- **Checking.** With the setting `check_for_updates` (default true) Core looks shortly after it starts and every six hours. A version found for the first time also produces a `notice` of kind `update_available`. A failed background check is silent; `updates.check` reports it in `error`.
- **"Update now"** calls `updates.install` with the version on screen. -32005 when that is no longer the version on offer, or an install is already running. Phases: `downloading`, then `installing` while the system asks for the owner's password. If the owner cancels or it fails, the phase returns to `idle` with `available` still set and `error` saying why.
- **Agents.** While runs are live, `updates.install` refuses with -32005 unless `stop_agents` is true; the message names the agents that are working. Ask the owner, then call it again with `stop_agents: true`: this is the way that counts, because Core then stops the agents as late as possible. A client may also call `runs.stop_all {reason: "update"}` first and `updates.install` after it; then the agents stand still during the download, and everything else is the same. Core downloads first and stops the runs just before the installer starts; their sessions get `interruption.cause = update`. If a run cannot be stopped, nothing is installed. If the install is refused or fails, or the owner cancels the password question, the agents are offered again, whichever way stopped them (`terminal_wanted`). Without `stop_agents`, an agent that was started during the download also keeps the update from being installed (`error` says so).
- **Restart.** The installer replaces Core, so the connection drops. Agents were stopped before, and come back when the client registers its terminals with the new Core. After reconnecting, a client compares its own version with `current_version`: if Core is newer, the client's files were replaced too and it must be started again. A client in which the owner pressed "Update now" restarts itself; any other shows "Switchyard was updated to X" with a "Restart Switchyard" button. An unchanged `current_version` after reconnecting means it was not installed.
- **"Later"** hides the message until the client is started again or a newer version appears; Settings still shows it.

## Agent caller restrictions

Each local session has its own socket, mode 0600 in a private directory outside Core's data directory (`$SWITCHYARD_AGENT_SOCKET_DIR`, else `$XDG_RUNTIME_DIR/switchyard-agents` on Linux, `$TMPDIR/switchyard-agents` on macOS). Its path is `SWITCHYARD_SOCKET` in the agent's environment. It serves only `hook.check`, `hook.event`, `hook.permission`, `creds.aws` and `creds.git`, and only for that session: any other method is -32003, any other `session_id` is -32001. It is closed when the session ends or Core stops and recreated at the same path when Core recovers the session. Remote sessions get a socket of their own too: the Runner opens one per session on its host (`runner.exec` ops `open_agent_socket`/`close_agent_socket`), and it refuses any other method or `session_id`, like the local one. Setting `sandbox_agents` (admin, default true) makes the agent CLI run in its OS sandbox (Claude `sandbox` settings, Codex permission profile) that allows only that socket, hides Core's data, the main socket, the owner's tmux sockets and credential locations, and refuses unknown network hosts (`strictAllowlist`; see "Approving a network host").

**Whose socket it is.** A socket only answers the agent it belongs to. Core looks at the process that connects: the nearest agent above it has to be this session's own run (`yard run` or its CLI), and a process that is below no run has to carry this session's mark (`SWITCHYARD_SESSION_ID`) and no other. Anything else, and a process that cannot be read, is -32003. The Runner checks the same way on its host. For Claude Code on Linux the folder with the sockets is also hidden in the sandbox, except the session's own socket (`docs/sandbox.md`).

**On Core's main socket** an agent decides and changes nothing: a caller that is below a run or carries an agent's mark gets -32003 for everything except these reads: `agents.programs`, `connectors.list`, `extensions.available`, `extensions.get`, `extensions.list`, `extensions.warnings`, `hosts.list`, `machine.status`, `marketplaces.list`, `policies.known_gaps`, `policies.list`, `repos.list`, `sessions.attach_command`, `sessions.brief`, `sessions.get`, `sessions.list`, `sessions.plan`, `sessions.rules`, `settings.get`, `system.ping`, `tool_files.list`, `tool_files.read` (`OPEN_TO_AGENTS` in `crates/core/src/call.rs`). A new method is refused until it is added there. The refusal comes before the parameters are read and before any admin token counts.

Agents run as the same user, so they can reach the socket. Hook policy treats `yard` administration commands and direct socket access from an agent as `block`.

## Answering an approval

1. The `PreToolUse` hook calls `hook.check`. For `ask`, Core records a pending Approval and emits `approval_requested`. With Claude the hook returns and the CLI shows its own prompt, whose `PermissionRequest` hook then waits for the answer; with Codex the hook itself waits (`hook.permission`, see "Direct terminal").
2. **Answered through Core** (the app or `yard approve`, whatever `answered_from` says): the decision is recorded and given to the hook that waits for exactly this call. Nothing is typed into the terminal. If no hook waits any more, the answer is kept for the same call for a short time, and the agent is told to make the call again. A deny with a note gives the note to the agent as the reason.
3. **Answered in the terminal:** the following `PostToolUse` event resolves the approval as allowed. A `Stop` or `UserPromptSubmit` event with it still pending resolves it as denied.
4. If Core is unreachable the hook answers `deny`. It never fails open.

Decisions and grants:

- `once` allows this one call. `session` allows it for the rest of the session: an exact grant for each part the owner was shown, and nothing else of the same kind. One outside file approved for the session does not open the others. `always` (admin) sets the capability's rule to `allow` in the stored profile; it is refused (-32602) for `local_commands` and for non-approvable capabilities. Both take effect on the next `hook.check`, which reads the profile and approvals fresh. An `ask` floor (for example "command name not statically known") is lifted only by an exact-detail grant; a `block` floor is never lifted.
- Codex hooks cannot ask, so `yard hook check --agent codex --wait-seconds` waits for the owner through `hook.permission` (see "Direct terminal") and prints nothing for `allow`, a deny with the reason otherwise, and exits 2 on every error. "Allow once" is one ticket: the hook that waits takes it, or, if none waits, the agent's next identical call within the retry time. It belongs to the whole call, is kept in memory only (after a Core restart the call is asked about again) and is taken under a lock, so two calls cannot both use it.

## More than one folder

An agent works in its workspace and may need another folder. When the owner opens one, the agent has full access to it for that session. The session's own workspace keeps its rules.

**Other computers.** What this section says holds for an agent on a host too, with the host's own folders: `extra_folders` and the folder of an approval are resolved by the Runner on the host (`~` is the host's home, a link is followed there), the approval says which computer it is, and the Runner's own folders there stay closed. The immediate yes for Claude's own prompt is judged on the host, at the moment of the call, by the paths the host resolves, never by paths of this computer. When the host cannot be asked, nothing is offered or opened and a write outside the workspace is blocked (`hook.check`) or refused (-32005 for `extra_folders`).

- `sessions.create` takes `extra_folders: string[]` (default empty). For an agent on another host they are folders there: the Runner expands `~`, resolves and checks them, and `sessions.create` is refused (-32005) when that host cannot be asked. `Session.extra_folders` lists the resolved paths (omitted when empty). They are kept across resume, reboot and `sessions.retry`, and end with the session. "Allow all folders" in the new agent forms (off by default) sends `["/"]`: nothing is asked or refused because of where it is, in the session's own workspace (`.env`, `.claude`, `.git/hooks`) and in Switchyard's own data too. Such an agent can approve its own requests. `Session.other_agents` (omitted when empty; set when the session is created, so it is in the answer of `sessions.create`) names the other running agents on the same host that already have this session's folder or one of its opened folders, and `Approval.folder.other_agents` (omitted when empty) names those that have the offered folder. Both only inform the owner; nothing is refused and nothing more is asked. `Session.extra_folder_git` (omitted when empty) records, per folder, the git directory outside it that belonged to it when it was opened (a linked worktree's or a submodule's; empty text for none), and `Session.folders_in_agent` the folders the running agent was started with. Each folder must exist, is resolved (links and `..` followed).
- `Approval.folder` (omitted when absent) is set by Core from the policy decision, never from the text of a command, when the only thing asked is writing outside the workspace: the git repository that contains the path, else the nearest folder that exists. It is absent for a compound command with other gated parts (also a second outside file), for one of Switchyard's own places, when the agent's host cannot be asked, and when the profile does not let the capability be approved. For an agent on another host everything is what that host shows, and `name` and `access` say which one it is ("infra on build-box"). Its fields are in the table below.
- `approvals.decide` takes `open_folder: bool` (default false). Only with `decision: session` and an approval that has `folder`, else -32602. Core checks the folder again (-32602 if it cannot be opened, -32005 if it now leads somewhere else, or the session is not running, or its plan is not approved), adds it to `extra_folders`, records the decision and restarts the agent in its own terminal with its conversation (as for a network host) and the next message "The approval was granted: <folder> is now open for writing in this session. Retry the same call now. Any other call that waited for an approval was ended by the restart, not refused: make it again too." The hook that waits for the answer denies the call so that it does not run twice, and says that the owner approved it and it was not refused; other pending approvals of the session are closed as denied, like on any restart, with a `note` that says they were not refused. A folder that is already open is not restarted for again: a second decision for it while a restart runs is left to that restart; otherwise the agent is told to go on (after a restart first, if its sandbox does not hold the folder yet, which is also what happens when Core starts and adopts the run of such a session). A waiting call in a folder the agent already holds is answered like any other. Without `open_folder` a decision means exactly that file; an approval with `only_whole_folder` refuses such a decision.
- **Claude's file tools outside the workspace** (Write, Edit, MultiEdit, NotebookEdit) in a session without an opened folder: Claude would refuse the write even after a yes, so the approval has `folder.only_whole_folder: true` and only `deny`, or `session` with `open_folder`, is accepted (else -32602). There is one such approval per folder, however many files are tried. Claude is told to stop and wait, and no hook waits: the approval stays open when its turn ends (the session is `waiting_on_me` with reason `approval`), opening the folder restarts Claude with the message above, and a denial is only recorded (the session then waits for the owner's next message). Where no folder can be offered the call is refused with the reason. Once a folder is open, Claude asks for a further outside file like for any other call: the approval is an ordinary one, and "only this file" is possible.
- **Shell commands outside the workspace**, and everything Codex writes: `folder.only_whole_folder` is always true, with or without an opened folder. The hook could allow the one file, but the sandbox around the command would still refuse the write. The hook waits for the answer as for any other call, and the question ends with it.
- **What can be opened:** any folder the owner approves or names. The one exception is Switchyard's own data folder (with the run records) and sockets, a Runner's `run.sock` and `control.sock` on this computer included (`Engine::own_places`, the only list): an agent that can write there could approve folders by itself. Such a place, or a folder in it, gets no `folder` and is -32602 in `extra_folders`; a folder above it (the home folder) opens without it, except `/`, which opens everything. The folder is resolved again when the approval is decided, at every launch and resume, and at every `hook.check`. For an agent on another host all of this happens there, and the exception is what the Runner owns there: its data folder with the run records, its run directory and its sockets. One that has become a link elsewhere or vanished is not opened, and the session's `known_gaps` says so ("The folder ... was opened for this session but is closed now: ..."). On a disk that tells letter case apart, `App` and `app` are two folders.
- **What opening means:** in the folder and everything below it nothing is asked or refused because of where it is: `.git` with its hooks and settings, `.claude`, `.env` files, nested repositories, `rm -rf`, `git reset --hard`, `git clean`. **An agent can change git hooks and git settings there, and your own git then runs them** the next time you use it in that folder; `known_gaps` says this for every opened folder. Rules that are not about folders hold there too: push, publishing, network, credentials and commands that run other code are decided as in the workspace. If the opened folder holds the session's own workspace, the workspace keeps its rules, except when the folder is `/`. Claude's Write, Edit, MultiEdit and NotebookEdit work there too, checked call by call by the hook. For that the session runs without Claude's own lock on writes outside the workspace (`blockWritesOutsideWorkingDirectories`) while a folder is open; outside the opened folders the hook asks or refuses, also when Core cannot be reached (docs/sandbox.md).
- `gh` commands that write ask when they run anywhere but in the session's own checkout, since gh acts on the repository of the folder it runs in, and also when `-R`/`--repo` names a repository other than the recorded origin (`GH_REPO` in the environment is not looked at yet).
- Plan gate: nothing is written anywhere before the plan is approved, extra folders included (Claude: the hook; Codex: its read-only profile carries no folder until the plan is approved).
- The first prompt names the extra folders, says other folders can be asked for (one question per folder and session), and to make a branch before changing another repository.
- The agent's socket serves only the four hook and credential methods, so an agent can neither decide an approval nor open a folder; `yard` inside a session talks to that socket.
- `sessions.diff`, finish and discard stay about the main workspace. Discard never touches an extra folder.

### The approval's folder

| Field | Type | Absent when | What the app shows |
| --- | --- | --- | --- |
| `path` | string | never | Nothing; it is the exact real path that is opened, links followed. Show `shown_path`. |
| `shown_path` | string | in approvals made by an older version (then show `path`) | The path. Characters that are invisible or change the reading direction are written out, such as `\u{202e}`. The approval's `detail` is written the same way. |
| `name` | string | never | The last part of the path, written out like `shown_path`; "home folder" for the owner's home and "whole computer" for `/`; for the button "Allow <name> for this session". |
| `access` | string | in approvals made by an older version | Always, as it is: the agent gets full access to this folder and everything in it for this session, git hooks and settings included. It also names git data outside the folder that opens with it, and says when Switchyard's own data lies in the folder and stays closed. |
| `about` | string | the folder is an ordinary one | As it is: one sentence saying what a special folder is (the whole computer, the home folder, logins or keys, files of Claude Code or Codex, what starts at login, start files of the terminal, programs found by name, a system folder). Information, not a limit. |
| `is_repo` | bool | never | Whether it is a git repository. |
| `dirty` | bool | never | When true: "It has uncommitted changes". Also true when this could not be found out in time. |
| `other_agents` | string[] | no other running agent has the folder | The names of the running agents that work there or have it open. Information, nothing is refused. |
| `only_whole_folder` | bool | false | When true, offer only "for this session" (`session` with `open_folder`) and "Deny": a single file cannot be allowed, because Claude or the sandbox would still refuse the write. |
| `no_dialog` | bool | false | Nothing. Core keeps such a question open after the turn, because no hook waits for its answer. |

## Plan first

When a session starts with plan-first (the request, else the setting for sourced or blank sessions) it is `planning`. Claude's own plan mode is not used, because its exit prompt has several "Yes" options that cannot be answered reliably. Instead the prompt tells the agent to investigate read-only and reply with the full plan as its final message. While `planning`, Core's `hook.check` blocks every Claude tool except `Read`, `Glob`, `Grep`, `LS`, `NotebookRead`, `TodoWrite`, `WebSearch` and `WebFetch`. When the agent stops (`Stop` event, whose payload has `last_assistant_message` or a `transcript_path`) Core stores the plan as a `plan` Note and the session becomes `waiting_on_me`/`plan_ready`. `sessions.approve_plan` restarts the agent with its conversation and the prompt "The plan is approved. Implement it now." (`running`); `sessions.request_plan_changes` does the same with "Revise the plan: <note> Reply with the full revised plan, then stop and wait for approval." and returns to `planning`. Codex has a real gate: while the plan is unapproved its generated profile extends the built-in `:read-only` (nothing in the workspace or the repository's git data can be written), also after a reboot or resume. The restart of `sessions.approve_plan` writes the normal profile.

## Credentials

Per-session files are written outside the worktree, in Core's data directory (`<data>/sessions/<id>/.switchyard/`, or `~/.local/share/switchyard/sessions/<id>/.switchyard/` on a remote host): the Claude settings (passed with `--settings`), the Codex profile (`CODEX_HOME` points there, with a link to the user's `auth.json`) and `aws-config`. The agent environment has `SWITCHYARD_SOCKET`, `AWS_CONFIG_FILE`, `AWS_SHARED_CREDENTIALS_FILE=/dev/null`, `AWS_PROFILE`, `AWS_EC2_METADATA_DISABLED`, `GIT_TERMINAL_PROMPT=0` and a git credential helper for `git:<host>` bindings. The environment is built from nothing, so `AWS_*` and personal tokens in Core's environment never reach the agent. Only bindings with `visibility: env_visible` are injected as variables.

`creds.aws` and `creds.git` fail unless the session is live (-32004 otherwise), the binding is in the session's policy `credential_bindings` (-32003 otherwise) and `use_credential_helpers` is `allow` after the session's overrides (-32003). A binding named `git:<host>` grants the git helper for that host (username `x-access-token`). An expired AWS SSO login is -32004, the session becomes `waiting_on_me`/`credentials_unavailable` and a `sso_login_needed` notice is emitted.

`CredentialKind` is `aws_role`, `aws_secrets_manager`, `one_password`, `keychain`, `kwallet`, `secret_service` or `env`. `reference` is a role ARN, a secret name or ARN (`name#key` picks one key of a JSON secret), an `op://` reference, a store item name or an environment variable of Core. For `keychain`, `kwallet`, `secret_service` and `aws_secrets_manager` it may be empty, which means the binding's `name` (so does `#key` with nothing before it). `aws_role` and `aws_secrets_manager` need `aws_source_profile` and `aws_region`. `env_var`, when given, must be an environment variable name.

`credentials.save` with a non-empty `secret` first writes the value into the store of the binding, creating or replacing it, and then saves the binding; when writing fails, nothing is saved. Without `secret`, the binding uses a value that is already there. Only the four kinds above that may have an empty reference take a value (-32602 otherwise). Key store items are under `switchyard` (Keychain and Secret Service service, KDE Wallet folder) with the reference as account, apart from the connector tokens under `switchyard-connector`. AWS Secrets Manager is used through the `aws` command line tool; the value goes to it on stdin. With `name#key` only that key of the JSON secret changes. A store failure or an expired AWS SSO login is -32004. The value is never returned, logged or kept in Core's data.

## Environment and tools

| Variable | Meaning |
|---|---|
| `SWITCHYARD_SOCKET` | Core socket |
| `SWITCHYARD_DATA_DIR` | Core data directory (database, per-session files) |
| `SWITCHYARD_CLIENT_ID` | the `client_id` a client gave `terminals.register`; set by the client in the environment of the terminal it starts, read by `yard run` (`--client-id` does the same and wins), never passed on to the agent |
| `SWITCHYARD_CLAUDE`, `SWITCHYARD_CODEX` | agent executables (for tests) |
| `SWITCHYARD_RUNNER_DIR` | on a remote host, the Runner's socket directory; on the Mac or Linux client running `yard host add`, where to look first for `switchyard-runner-linux-{amd64,arm64}` (then `../Resources/runner/` beside `yard`, then `/usr/lib/switchyard/runner/`) |
| `SWITCHYARD_SSH`, `SWITCHYARD_SCP` | override the ssh and scp programs `yard host add` runs |

Core and `yard` look for `yard` and `ssh` next to their own executable first (`Switchyard.app/Contents/Helpers`, `/usr/lib/switchyard`), then in the absolute entries of `PATH`.

`yard host add <name> <user@host>` checks the host over ssh (`BatchMode=yes`, `StrictHostKeyChecking=yes`, never relaxed), requires Linux with `git`, copies the matching Runner to `~/.local/bin/switchyard-runner`, links `~/.local/bin/yard` to it (the Runner binary is multi-call: invoked as `yard` it is the CLI, so remote agents call hooks through it), installs and starts the systemd user unit `switchyard-runner.service`, and only then registers the host with Core. The link starts the Runner by that path (`.local/bin/switchyard-runner bridge`), not through `PATH`, which a non-login ssh does not extend. Before it changes anything on the host, `yard host add` asks Core for the name and unlocks admin: a name that belongs to another target is refused with both targets named. The same name and target again is an update: the new Runner, link key and Core's record are replaced together (`hosts.add` for a known host with the same target replaces its key and answers the host; another target is -32005), the earlier Runner and key are kept until Core has accepted the new key, and any failure puts them back. If `yard host add` stops half way (killed, connection lost), run the same command again: it replaces the Runner, the link key and Core's record together. `--no-install` only registers: the Runner must already be at `~/.local/bin/switchyard-runner` on the host, and nothing is copied or started. `yard host remove <name> --drop-agents` is for a host that never comes back: it forgets the host's agents too, only while the host is not connected. `yard connector set <name>` reads a token from a no-echo prompt (or one line of stdin when piped), unlocks and calls `connectors.set_token`; `yard connector list` shows which are set.

### Finding the agent programs

Core is started by launchd or systemd with a short `PATH`, so it asks the owner's shell (`$SHELL`, as an interactive login shell, 5 seconds at most) for the real one. `claude` and `codex` are looked up there, then in Core's own `PATH`, `~/.local/bin` and `~/bin`. Every agent, and the CLIs behind `extensions.*`, get that same `PATH`. The answer is kept; a program that is missing makes Core ask again. A remote host does the same for itself.

The settings `claude_path` and `codex_path` (strings, default empty: automatic) name a program on this computer and always win. `~/` is allowed. `settings.save` refuses a new value that is not a full path to an executable file (-32602, the message says why). If a set path stops working later, the agent becomes `failed` with a reason that names the setting; no other copy is started instead.

`agents.programs` returns for each agent `{agent, source: "setting" | "found" | "missing", path: string | null, problem: string | null}`. `path` is the full path in use. With `source: "setting"` and a `problem`, the set path no longer works. The call can take a few seconds the first time.

**Other computers.** `Host.claude_path` and `Host.codex_path` name the programs of one host; empty means found automatically there. They are set with `hosts.add` for a known host (`yard host set NAME --claude PATH --codex PATH`): a field that is left out stays as it is, so an older client that saves the host does not clear it. A new path is looked at by the Runner with the rules above (`~/` is the host's home): -32602 when it cannot run there, -32005 when the host is not connected or its Runner is too old to look. The path is looked at again and used at every start there, for `hosts.check` and for the question whether Claude Code knows `--remote-control`. If it stops working, the agent becomes `failed` with a reason that names it. An older Core sends neither field; clients then hide the choice.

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
- A session's load is its CLI process and everything below it. Only sessions on this computer are included.
- **A null figure means the system does not tell** (for example a process that hides its counters). Clients show "Not available" for it; they never estimate it. Per-session network traffic comes from `/usr/bin/nettop` on macOS and from the TCP counters of the session's own sockets on Linux, so on Linux it leaves out UDP (QUIC). Processes are read every 2 seconds and added up into the 10-second point, so a burst of work (cargo, rg, a test run) is counted in full for processor time and, when a reading saw it, for memory, disk and network and for the `processes` list of that point. What is still missed: disk and network traffic of processes that live shorter than about 2 seconds, and the network traffic of a process that ends before `nettop` reports it (macOS). Their processor time is not missed: it is counted through the parent that collected them. A session's `memory_bytes` in a point is the mean of those readings, so it matches the averaged `cpu_percent`. A sleep of the computer leaves a gap in `history` instead of a point.
- `processes` are grouped by name, the heaviest first, at most 8. `folder_bytes` is measured in the background at most every 10 minutes and is null until then.
- There is no event for new samples. Clients poll every 10 seconds, only while the screen is visible.

### Containers

`docker` (absent from an older Core and until the first look): `{state, name, version, images_bytes, volumes_bytes, containers}`. `state` is `running`, `not_installed`, `not_running` or `no_access`; treat an unknown one as `not_running`. The rest is empty unless it is `running`.

```json
{"state":"running","name":"Docker Desktop","version":"29.3.1","images_bytes":24600000000,"volumes_bytes":8100000000,
 "containers":[{"id":"a81d55e0c9f2","name":"retry-api-1","image":"retry-api:dev","project":"retry","service":"api",
   "session_id":"s1","relation":"own_folder","health":"unhealthy",
   "load":{"cpu_percent":3.0,"memory_bytes":408000000,"disk_bytes_per_second":200000.0,"network_bytes_per_second":400000.0},
   "memory_limit_bytes":1073741824,"cpu_history":[2.5,null,3.0],"ports":["8081 -> 8080"],
   "folder":"/Users/me/switchyard/worktrees/infra/retry","mounts":["/Users/me/x/services/api -> /app"],"volumes":[],
   "started_at":"...","restarts":3}]}
```

- Core only reads from Docker, over the local socket. It never starts, stops or changes a container, and never reports environment variables or the command line, which can hold secrets.
- `relation`: `own_folder` when the Compose folder or a mounted folder is the agent's folder or inside it; `repository` when it is only inside the repository the agent works in (the owner may have started it); else `none`. The most exact folder wins. It is never guessed from names.
- `cpu_percent` is a share of the whole computer, although Docker itself counts per core. `cpu_history` has one entry for each point of `history`.
- `health` is `healthy`, `starting`, `unhealthy` or `none` (no health check).
- A caller that is an agent gets `machine.status` without `docker`.
- Core looks at Docker only while somebody looks at it: from the first `machine.status` of the owner, every 10 seconds, until about 2 minutes after the last one. After that, while containers still run, it reads them once a minute so `cpu_history` has no holes; when Docker is stopped or has nothing running it asks nothing (a call counts as activity for Docker Desktop's resource saver). The first answer does not wait: it is `not_installed` at once on a computer without Docker, otherwise `docker` is absent until the first look is done. Rates need two readings, so a new container has `null` loads for the first seconds.
- The socket is `DOCKER_HOST` when it is `unix://`, else the current Docker context's, else `~/.docker/run/docker.sock`, `/var/run/docker.sock` and `$XDG_RUNTIME_DIR/docker.sock`. Never tcp or ssh. `no_access` means the socket exists but this account may not use it. `images_bytes` and `volumes_bytes` come from `/system/df` at most every 10 minutes and are `null` until the first answer. A `memory_bytes` figure leaves out the page cache, like `docker stats`. Text of at most 300 characters without control characters; at most 200 containers.

### Usage of one model

There is no method for it: `usage.history` has an entry per day, session and model, so clients add them up. To compare with the period before, ask for twice the days (at most 366) and use the first half only for the comparison. Dated versions of one model count as one model.

## Remote control

`sessions.create {remote_control?: bool}` (absent: the setting `remote_control`, default true) starts Claude Code with `--remote-control`, so the owner can follow and steer the agent from claude.ai or the Claude app. `Session.remote_control` says what was chosen; it also holds when the agent is resumed. Sessions from before this field are off.

- Codex has no such option for a single agent: the value is ignored and `Session.remote_control` is false.
- It needs a claude.ai login on the computer the agent runs on. With an API key Claude Code starts normally with it off and says nothing.
- While it is on, Anthropic stores the conversation, tool activity included. Clients say so next to the switch.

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

Agents run in the terminals of the app (or of `yard attach`), and quitting the app stops them. A restart of Core alone does not: `yard run` finds the new Core and its agent is adopted. Whenever an agent was stopped or lost before it was finished (quit, reboot, crash, logout, update), Core offers it again: same workspace, same policy, same conversation. A resumed agent waits for input; it does not continue on its own. Pending approvals from before the interruption are closed as denied, because nobody waits for the answer any more. An agent becomes `failed` only if it can't be resumed, and `sessions.retry` tries again.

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

Codex's own network proxy refuses a host that is not in the profile it was started with, whatever the hook said. A decision works as described under "Approving a network host". A Codex call that asks to leave the sandbox (`sandbox_permissions: "require_escalated"`) is blocked outright with its own wording; it is never approvable.

## Folder trust

Both agents ask "trust this folder?" in every folder they have not met. A session only reaches that point after the owner chose the folder and, for a repository with project config, accepted it (`needs_project_consent`). Claude: the owner answers the dialog in the terminal; `~/.claude.json` is never edited. Codex: Core writes `[projects."<folder>"] trust_level = "trusted"` into the generated profile at every launch (Codex saves its own answer in that file, which Core rewrites on resume). For Codex the consent also covers `.codex/config.toml`, `.codex/hooks.json` and `.codex/rules/*`, because trusting the folder lets them run.

## Approving a network host

The hook is not the agent's network proxy. Claude's sandbox proxy and Codex's proxy both refuse a host that is not in the settings/profile the agent was started with, however the hook answered. So approving a `network_outside_allowlist` approval (any decision but deny) records the decision, adds exactly the approved host(s) to the session's own settings/profile, restarts the agent with its conversation (`--resume`/`resume`) and with "The approval was granted. Retry the same call now." and the sentence about other calls above as its next message. The hook that waits denies the call and says that the owner approved it. The owner sees a `warning` on the approval: it opens the host for everything the agent runs in that period, scripts included.

- `once`: the host closes again. When the turn has ended and the approved call is used up or expired, the hook refuses every further call to that host at once; the sandbox itself closes with the next start of the agent. That is at the latest the owner's next message: `UserPromptSubmit` is blocked, and Core restarts the agent with the host closed and the same message. When the approval expires, Core restarts an idle agent for it only if its terminal is not on screen and nothing is waiting, so that typed text is never lost. During the turn in which the host was approved any command can reach it, including ones the hook cannot see; commands the hook sees still go through policy.
- `session`: the host stays until the session ends.
- `always`: the host joins the policy's `network_allowlist`; the rule itself stays `ask`.
- Claude's sandbox always sets `strictAllowlist`, so unknown hosts are refused outright and Claude's own non-modal "Allow <host> in the sandbox?" box (whose answer would bypass Switchyard's record) is not offered, also for hosts a script contacts.
- A Codex call that asks to leave the sandbox (`sandbox_permissions: "require_escalated"`) is blocked with its own message and is never approvable.

## Plan gate, project consent, hosts and AWS (security findings)

- **Plan gate.** `Session.plan_first` and `Session.plan_approved` (both omitted when false). `plan_approved` is set only by `sessions.approve_plan`. A plan-first session without it is gated in every state: the hook refuses everything but read-only tools, Codex runs with its `:read-only` profile (also after a host approval, a retry, a resume, a reboot), an answered approval returns it to `planning`, and `sessions.retry` (with or without `start_over`) keeps the plan prompt. Sessions stored before these fields existed count as not approved while they are `planning` or have a plan waiting.
- **Project consent.** `outside_policy` lists the entries as the scan gives them (hooks, then risky settings such as `statusLine = {...}`, values in full). `Session.unreviewable_files` (omitted when empty) lists files that cannot be shown (symlink, too large, not parseable, too many rules) with the reason: the session is refused, `needs_project_consent` is true, trust is never accepted (`sessions.retry` with `trust_project_hooks` answers -32005 conflict) and only `isolate_project` (Claude: `--setting-sources user` plus `--strict-mcp-config`, so project and local settings, CLAUDE.md, skills and `.mcp.json` are ignored) or discarding is offered. Codex has no isolation switch.
- **Hosts.** The host an approval opens is data from the policy decision (`Approval.host`, `GatedPart.host`), never parsed from the command text. Only Bash-style tools carry one: a WebFetch approval opens nothing, is answered on screen, and its `warning` says only this fetch is allowed. "Allow for this session" of a network call covers exactly that call (host and tool). A `once` host closes: after the turn (see above), at the grant's expiry (`once_retry_ttl`, a timer) even if the agent never retried, and on any resume that is not the deliberate restart of an approval (reboot, crash, retry), and a live agent found at Core start.
- **AWS.** At launch and resume the profile's `aws_regions` are united with the `aws_region` of the `aws_role` bindings it uses; only then are `sts`, `iam` and `*.<region>.amazonaws.com` opened. A git or keychain binding opens no AWS host.
- **Folders the owner opened.** At every launch and resume Core reads `~/.claude/settings.json`, `~/.claude/settings.local.json` and, unless the session is isolated, the project's `.claude/settings.json` and `settings.local.json` on the session's host (through the Runner for a remote host; a symlink is never followed) and passes the folders they open for writing (`permissions.additionalDirectories`, `permissions.allow` entries `Edit(<dir>/**)`, `Write(<dir>/**)`, `sandbox.filesystem.allowWrite`; `~`, `//abs` and relative forms expanded as Claude does) to the sandbox as write-protected. A file that cannot be read or parsed does not stop the agent; it appears in the session's `known_gaps`.

## Direct terminal

Design and reasons: `docs/direct-terminal.md`. This section is the contract. Core 0.1.1 and older ran agents in tmux instead: they lack the capability and answer -32601 to every method below.

**Capability.** `system.ping` always returns `capabilities: ["direct_terminal"]`: Core serves all methods below and offers launches. A client that does not find it talks to an older Core and says that Core needs an update. Unknown capability names are ignored.

**Who may call.** `runs.claim`, `runs.started`, `runs.exited`, `runs.adopt` and `terminals.register` are served on the main socket only. The per-session agent socket, and the Runner's agent socket, answer -32003. (A host's link has its own rule, see "Other computers".) The Runner's `run.sock` and `control.sock` are hidden in both generated sandboxes, here and on hosts. Core also refuses (-32003) a `runs.claim` whose peer process, or one of its ancestors, belongs to a registered run: an agent cannot start or take over an agent. No method here takes admin. The caller sends no launch content, only a session id: everything in the `Launch` comes from what Core stored.

### Types

`Launch`: `{run_id, generation, kind, argv, env, cwd, stop}`. `kind` is `local` (`argv` is the CLI, started with `env` in `cwd`; `env` is exactly the CLI's environment, to which `yard run` adds only the terminal variables of the design) or `ssh` (`argv` is the `ssh -tt` command; `env`, `cwd` and `stop` may be absent). `generation` grows with every offer for the session. `stop` is `{term_wait_ms, kill_wait_ms}`: wait after SIGTERM to the CLI (default 5000) and after SIGTERM to what it left behind (default 2000) before SIGKILL. **`env` holds secrets**: it is never written to a log, an error text, argv or a `Debug` output, and the result of `runs.claim` is excluded from request logging.

`RunExit`: `{exit_code?, signal?, cause}`, `cause` one of `exited`, `terminal_closed`, `stopped`, `restart`, `connection`.

`Interruption`: `{cause, was_working, at}`, `cause` one of `app_quit`, `terminal_closed`, `connection`, `core_lost`, `update`, `unknown`. `was_working` is true when the last turn event was not `Stop`, `Interrupt` or `StopFailure`.

`Session` gains, all omitted when empty and defaulted when absent:

- `terminal`: `none` (no run, none wanted), `wanted` (a launch is offered, waiting for a terminal to claim it; text: "Starts when Switchyard is open"), `live` (a run is live in the terminal of a registered client, see `terminals.register`), `elsewhere` (a run is live in a terminal of no registered client: `yard run` or `yard attach` in the owner's own terminal). The field is global, not per client: a client that has a terminal widget for the session but did not claim the live run shows "Open in another window" with "Bring it here" (`runs.claim` with `take_over`).
- `interruption`: how the last run ended without the agent being finished; cleared when the next run starts.
- `last_message`: the last message of the agent's most recent turn, kept after it ended.
- `last_event_at`: when the last hook event arrived.

`WaitingReason` gains `terminal` (the CLI asks something Core cannot see: trust dialog, login, update notice, sandbox network prompt; the owner answers it in the terminal; cleared by the next hook event) and `interrupted` (stopped in the middle of its work; offer Continue). Clients must show unknown reasons as plain "waiting".

### Methods

`runs.claim {session_id, take_over?: false, client_id?}` returns a `Launch` and makes the calling connection the run's connection. `client_id` is the id given to `terminals.register`; absent for a terminal that is not a client's. A launch can be claimed once: the offer is consumed. When nothing is offered yet and the agent may run, Core builds the launch for the claim: this is how a client starts an agent that Core does not bring back by itself. The answer can take up to 45 s. With `take_over: true` and a live run, Core stops that run correctly (its `yard run` reports `cause: stopped`), then offers and returns a resume. Errors: -32001 unknown session; -32005 nothing is offered (the message says why: needs project consent, plan gate, not started, finished), or a live run exists and `take_over` is not set (the message names who holds it); -32003 as above; -32602 bad params.

`runs.started {run_id, pid, pgid, process_start_time}` on the run's connection. `process_start_time` is the start time of `pid` in Unix microseconds, as the machine screen reports it; the same pid with a start time that differs by 2 s or more is another process. Errors: -32001 unknown `run_id`; -32005 the run was superseded.

`runs.exited {session_id, run_id, exit_code?, signal?, cause}`: the CLI and what it left behind are gone. Core records an `Interruption` unless the agent had finished. A run Core does not know (it restarted and the run was not adopted in time) is still recorded by `session_id`, with `cause` as reported. Errors: -32001 unknown session.

`runs.adopt {session_id, run_id, generation, pid, pgid, process_start_time}`: `yard run` found Core again while its CLI kept running; allowed during the 5 s window after Core starts, and any time later for a run Core still knows. Core checks that the pid exists with that start time. Errors: -32001 unknown session; -32005 run or generation not known, pid gone or start time different: `yard run` then stops its CLI and ends.

`runs.stop_all {reason}` (`app_quit` or `update`) tells every run to stop, and answers when all ended or after 10 s with `{stopped, remaining}`. It is how a client quits.

`terminals.register {client_id, on_screen?}`: the calling connection can host agent terminals; it must also call `events.subscribe` to receive `terminal_wanted`. Calling it again updates `on_screen`, the session the owner is looking at (resumed first; an agent with no activity for 3 days is not offered for being looked at, a `runs.claim` starts it). The registration ends when the connection closes. Core sends the event `terminal_wanted {session_id}` to one registered connection at a time for a session with `terminal = wanted`; the client creates a terminal for it, shown or not, and runs `yard run <session_id>` in it (`yard run` takes the `client_id` from `SWITCHYARD_CLIENT_ID`).

`sessions.continue {id}`: for a session `waiting_on_me` with reason `interrupted`; Core restarts it with its conversation and the prompt "You were interrupted. Check what is already done, then continue." and returns the session. -32005 in any other state; -32001 unknown.

`hook.permission {session_id, tool_name, tool_input, cwd?, approval_id?, wait_seconds?}` is called by `yard hook permission` (the `PermissionRequest` hook) and by `yard hook check --agent codex --wait-seconds`, and waits for the owner's decision on the approval of this very call. It is served on the session's own agent socket and on its host's link only: -32003 on Core's main socket, -32001 for another session. An approval belongs to the whole call (tool, all of its input except the `description` of a command, and `cwd`), never to the text shown for it. With `approval_id` (as `hook.check` returned it) the call must be the one it was asked for; without it Core takes the oldest approval of the same call that no other hook waits for, and with none the answer is `undecided` at once and the session shows `waiting_on_me` with reason `terminal`. One exception, for Claude only: a call that `hook.check` has just allowed, and that writes nothing but what lies in folders opened for the session, is `allow` at once, because Claude asks before it writes `.git`, `.claude`, `.vscode` and the like whatever the check said. It counts once for each such check, is looked at again against the opened folders of that moment, and ends when the call has run, when a later check of the same call is not `allow`, or when the turn is over. It is never given to Codex. It is not given on a remote host yet, where no folder can be opened. One hook waits per approval; a hook whose connection ends frees it, so that the answer is not used up for nobody. "Allow once" allows one call: the waiting hook's, else the next identical `hook.check` (within the retry time); if the agent ended its turn meanwhile, Core restarts it with the prompt to make the call again. Result `{answer: "allow"|"deny"|"undecided", message?}`: `allow`/`deny` after a decision (`message` is the owner's note, or why the call has to be made again: the approval was used up, or it opens a host and the agent is being restarted), `undecided` when the wait ended (never longer than `wait_seconds` and 3540 s, time asleep included) or the call was answered in the terminal; Claude then shows its own dialog and the Codex check denies. The first answer is the only one, whether it was given in the app or in the terminal: a second `approvals.decide` is refused with -32005; if the session is no longer running the answer is `deny`. On a remote host the Runner passes the call on for `wait_seconds` and a margin, counts such calls apart from the others (up to 32 for one agent and 1024 on a link; one more is refused, which denies the call), and sends the notification `rpc.cancel {id}` up the link when the hook has gone. `yard hook permission` prints Claude's/Codex's `PermissionRequest` decision, and nothing for `undecided`. If Core is unreachable or does not answer in time the hook denies, never allows; `yard` ends 50 s before the CLI's own limit of an hour, by a clock that counts sleep, because Codex runs a command whose hook was cut off.

`hook.event` answers `{}`, or `{block: string}` for a `UserPromptSubmit` that must not start a turn (a host that was open for one call is still open): `yard hook event` then tells the CLI to block the message with this text, and Core restarts the agent with the same message.

`hosts.check {name}` returns `{host, connected, clis: [{agent, found, path?, version?, logged_in?, problem?}]}`, Claude Code then Codex; `logged_in` is null when the CLI cannot tell. `local` is allowed. -32001 unknown host. For `local` the program chosen in Settings counts. A host that is not connected answers `connected: false` and the `clis` found earlier, or an empty list.

`Host.status` is `connected`, `connecting`, `disconnected` or `needs_update`: the Runner there is too old for this Core (`daemon_version` says which), nothing is sent to it, and clients show "Update Switchyard on this computer". Then `Host.update_command` holds the exact command (`yard host add <name> <target>`, quoted where a shell needs it) for the owner to run on the computer Core runs on; clients only show it, as text that can be selected. It is absent in every other state. Core never updates a host by itself.

**After an update from 0.1.1 or older.** Those versions ran agents in a private tmux server. An old agent and its resumed copy must never use one conversation, so Core ends the old ones before it offers anything: it asks the system which process listens at `<data>/tmux/server.sock` and ends what runs below it, SIGTERM first. The sessions are then offered again (`interruption.cause = update`). If that cannot be done, or a process of such an agent is still there, the session is not offered: it is `waiting_on_me` / `interrupted`, `failure_reason` says why, `runs.claim` answers -32005 with it, and only `sessions.continue` starts the agent. Core looks again at its next start. A Runner does the same at its start for its own agents on `tmux -L switchyard`. Neither needs a tmux program.

**Other computers.** Core and Runner speak link protocol 2 (`docs/remote.md`). Core names itself in `runner.hello` with a `core_id` it keeps in its data folder, so its own restart does not stop a host's runs; a copied or renamed folder makes another Core with an id of its own, because a host never hands runs over. For a session on a host `runs.claim` first gives the launch to the Runner (`offer_launch {session_id, generation, launch}`, valid 30 s) and then answers with the ssh command; -32005 when the Runner does not take it. Core puts the host's own `HOME` into the environment, the Runner adds `PATH` and finds the program. On a host's link Core serves `runs.started`, `runs.exited` and `runs.adopt` besides the hook and credential methods, for sessions on that host only (-32001 otherwise). `runs.adopt` from a host is accepted only for the very run (`run_id` and `generation`) Core has for that session and has not told to stop; the Runner stops everything that is refused (-32005). A Runner that was restarted accepts `runs.adopt` on `run.sock` before Core is back and asks Core then; without a Core for 60 s it stops the run. `yard run --host` ends with 255 when its CLI did not end by itself, which the `yard run` at the other end reports as `cause: connection`.

**Whose process it is.** With the capability the name of an agent's own socket also depends on Core's data folder. Core ends a process only if a run record written in this very folder names it, or if it has the session's id and exactly this socket in its environment: another Core of the same user, for example on a copy of the folder, keeps its agents.

### Events and run-side messages

`terminal_wanted {session_id}`, an `Event`, as above.

Core sends two notifications (no `id`, no answer) on a run's own connection: `restart` (params `{generation}`, the run it is meant for; `yard run` ignores one for another run: stop the CLI, restore the terminal, claim the next launch with `runs.claim`, start it in the same terminal; Core has already stored that launch with the new prompt) and `stop` (`{}`: run the stop sequence, report `runs.exited`, exit). `yard run` answers with `runs.exited` (`cause: restart` or `stopped`). If the run's connection closes without `runs.exited`, Core treats `yard run` as gone, waits for `runs.adopt`, and after the window records `interruption.cause = unknown`.

### Compatibility

`sessions.attach_command` returns `[<yard>, "run", <id>]` (the argv of a terminal that hosts the agent). `Session.tmux_target` stays, empty and ignored, for one release. A client must ignore the new fields when it does not know them.

## Removing sessions

`sessions.finish` and `sessions.discard` end a session (`done`); the session stays on the list until the owner removes it with `sessions.remove`. The call answers for every id: `removed` are gone, `kept` stay with a `reason` in plain words (a client may show it as it is).

- Only `done` or `failed` sessions are removed. Anything else, and an unknown id, is kept with a reason. Repeated ids count once.
- Nothing of the owner's work is touched: no worktree, branch, folder or scratch folder is deleted or changed. A folder that still exists is not an error; the client says that it stays, and where (`path` of the session it already has). Deleting files remains the job of `sessions.finish` and `sessions.discard`.
- Nothing that runs is stopped: a session whose agent process is still alive (for example a `failed` one) is kept, with the reason. On a remote host that cannot be asked, the session is kept too.
- Core's own files of the session are deleted: its private directory (settings, approvals, the agent's own Codex home), its agent socket and its stored request. Before that, the last of its usage is read.
- The usage history stays complete: every figure of `usage.history` and `usage.summary` is the same before and after. Only `state` of the session in `UsageHistory.sessions` becomes null, as for a discarded one. Undecided approvals of the session are dropped; decided ones stay for the history.
- An inbox item linked to the session is unlinked (`session_id` null), so it can be sent again; `inbox_changed` is sent.
- Subscribers receive `{"type":"session_removed","data":{"id"}}` for each removed session. The session does not come back after a Core restart or a reconnect (clients re-list). A client that gets -32601 talks to an older Core: it hides the feature.
