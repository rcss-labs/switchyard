# Workspace association: suggested repository, and more than one repository per agent

Owner's request: when an agent is created from a ticket, message or text, Switchyard works out with a headless Claude Code or Codex which repository it needs and fills it in; the owner can change it before the agent opens. An agent is not locked to that repository: the owner allows another folder or repository once per session.

## Part 1: suggestion (Core)

`workspace.suggest {source_item_id?, text?, agent?}` -> `WorkspaceSuggestion {primary: RepoCandidate|null, also: RepoCandidate[], confidence: high|medium|low|none, reason: string, method: link|agent|none, problem: string|null}`; `RepoCandidate {path, name}`. App socket only, never the agent socket.

1. Candidates, this computer only: saved repositories (`repos.list`), repositories of earlier sessions, and git repositories that are direct children of the parents of those and of `graduate_root`. Never the home folder's children as a whole, no deeper walk, no symlinks followed, at most 200 (most recently used first). Worktrees of a repository are not candidates. Description: first heading and first sentence of README, 200 characters at most; plus `owner/name` of `origin`, without credentials.
2. `method: link`, no model: the item's URL or text names a pull request, issue or repository URL whose `owner/name` is the origin of exactly one candidate -> confidence high.
3. `method: agent`: one headless call, smallest model, prompt on stdin, answer by JSON schema with ids `r1..rn` (never paths). An id that is not in the list is dropped. Limit 25 s, then the process group is killed. One at a time per item; the answer is kept in memory per item and `updated_at`.
   - Claude: `claude -p --model haiku --safe-mode --tools "" --strict-mcp-config --no-session-persistence --output-format json --json-schema <schema>`; read `structured_output`.
   - Codex: `codex exec --ephemeral --ignore-user-config --ignore-rules --skip-git-repo-check -s read-only --disable shell_tool --disable unified_exec -c web_search="disabled" -c model_reasoning_effort="low" --output-schema <file> --color never --json -`; read the last `agent_message`. Also disable apps, plugins, hooks, browser_use, computer_use, multi_agent, image_generation, view_image. An older Codex that refuses an option gives a `problem`, never a run with fewer limits.
   - Runs in a new empty private folder, with the scrubbed agent environment (no AWS or personal tokens). Program from `Engine::program(agent)`.
   - Ticket text is data from other people. It can influence only which known repository is proposed. `reason` is shown as plain text, one line, 200 characters at most.
4. Every failure is an answer with `method: none` and a `problem` in words; it never blocks creating an agent. Item text is cut at 8 KB.
5. `Settings.suggest_workspace: bool`, default true. Off: only step 2. docs/api.md says what is sent to the AI provider: the item's text, and the names, origins and descriptions of candidate repositories.

## Part 2: more than one folder (Core and policies)

- `CreateSession.extra_folders: string[]` (default empty) and `Session.extra_folders: string[]`: folders the owner opened for this session. The agent has full access to them. Kept across resume and reboot, gone with the session.
- `Approval.folder|null` (fields in docs/api.md): set by Core from the policy decision, never parsed out of text, when the only thing asked is writing outside the workspace. It is the git repository that contains the path, else the path's existing parent folder.
- `approvals.decide` gets `open_folder: bool` (default false), only with `decision: session` and an approval that has `folder`; else -32602. It opens that folder for the rest of the session: added to `extra_folders`, and the agent restarted with its conversation as for hosts (nethosts.rs), then told to retry. Without `open_folder` every decision means what it means today: exactly that file. That is possible only for Claude's file tools while a folder is open: everything else that writes runs in the sandbox, which would refuse the one file (`only_whole_folder`).
- One question per folder and session: later writes there are not asked about.
- Owner's decision: once the owner approves a folder, the agent has full access to it, without limits. Any folder can be approved. The approval shows the real path, says that the access is full, and says in one sentence what a special folder is (logins, start files, programs, the home folder).
- One exception: Switchyard's own data folder and sockets, because an agent that can write there could approve further folders without the owner. A folder above them opens without them.
- Agents on another host: switched off until 0.1.3, a write outside the workspace is refused there. Designed as the same, with the folders of that host. The Runner resolves and checks them, the approval says which computer it is, and its own data folder and sockets there are the exception. Without an answer from the host nothing is offered or opened.
- A folder is resolved again at every launch: one that has since become a link elsewhere is not opened, and `known_gaps` says so.
- Nothing in an opened folder is read-only and nothing there asks again, destructive commands included. An agent can change git hooks there, and your own git then runs them. The session's own workspace keeps its rules.
- Pushing from an extra repository stays `ask` (the session owns no branch there). Force pushes and default branches stay as they are.
- Other running agents in a folder are named to the owner (`other_agents`), never refused. `gh` writes ask outside the session's own checkout. An approval for an already open folder still tells the agent to go on.
- Plan gate: nothing is written anywhere before the plan is approved, extra folders included.
- An agent cannot open a folder itself: its socket has no such method, and `yard` in a session cannot decide approvals.
- The first prompt names the extra folders, and says that other folders can be asked for, and to make a branch before changing another repository.
- `sessions.diff`, finish and discard stay about the main workspace. Discard never touches an extra folder.

## Part 3: the apps (macOS, GNOME, KDE)

- New agent and "Send to agent": the repository field fills in from `workspace.suggest`, at once for an inbox item, and for typed text when typing pauses for 1.5 s and it has at least 20 characters. "Finding the right repository…" beside the field, which stays usable; Create never waits. A choice of the owner is never overwritten.
- Under the field: the reason, in plain text. Low confidence or none: nothing is filled in, "Not sure which repository this needs", with the candidates as a hint.
- "Also allow changes in": the suggested other repositories, unticked, and "Add folder…". Ticked ones become `extra_folders`. For another host the suggested repositories are not offered, because they are on this computer; a folder there is typed. Each host keeps its own list in the window.
- Approval card with `folder`: the main button "Allow <name> for this session" (`session` + `open_folder`), then "Only this file" (not when `only_whole_folder` is set: that answer is refused), then Deny. `dirty`: "It has uncommitted changes".
- The agent's Info lists its folders. Settings has the switch, with what is sent.
