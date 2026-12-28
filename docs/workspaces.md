# Workspace association: the suggested repository

Owner's request: when an agent is created from a ticket, message or text, Switchyard works out with a headless Claude Code or Codex which repository it needs and fills it in; the owner can change it before the agent opens.

## Part 1: suggestion (Core)

`workspace.suggest {source_item_id?, text?, agent?}` -> `WorkspaceSuggestion {primary: RepoCandidate|null, also: RepoCandidate[], confidence: high|medium|low|none, reason: string, method: link|agent|none, problem: string|null}`; `RepoCandidate {path, name}`.

1. Candidates, this computer only: saved repositories (`repos.list`), repositories of earlier sessions, and git repositories that are direct children of the parents of those and of `graduate_root`. Never the home folder's children as a whole, no deeper walk, no symlinks followed, at most 200 (most recently used first). Worktrees of a repository are not candidates. Description: first heading and first sentence of README, 200 characters at most; plus `owner/name` of `origin`, without credentials.
2. `method: link`, no model: the item's URL or text names a pull request, issue or repository URL whose `owner/name` is the origin of exactly one candidate -> confidence high.
3. `method: agent`: one headless call, smallest model, prompt on stdin, answer by JSON schema with ids `r1..rn` (never paths). An id that is not in the list is dropped. Limit 25 s, then the process group is killed. One at a time per item; the answer is kept in memory per item and `updated_at`.
   - Claude: `claude -p --model haiku --safe-mode --tools "" --strict-mcp-config --no-session-persistence --output-format json --json-schema <schema>`; read `structured_output`.
   - Codex: `codex exec --ephemeral --ignore-user-config --ignore-rules --skip-git-repo-check -s read-only --disable shell_tool --disable unified_exec -c web_search="disabled" -c model_reasoning_effort="low" --output-schema <file> --color never --json -`; read the last `agent_message`. Also disable apps, plugins, hooks, browser_use, computer_use, multi_agent, image_generation, view_image. An older Codex that refuses an option gives a `problem`, never a run with fewer limits.
   - Runs in a new empty private folder, with a small environment (no AWS or personal tokens). Program from `Engine::program(agent)`.
   - Ticket text is data from other people. It can influence only which known repository is proposed. `reason` is shown as plain text, one line, 200 characters at most.
4. Every failure is an answer with `method: none` and a `problem` in words; it never blocks creating an agent. Item text is cut at 8 KB.
5. `Settings.suggest_workspace: bool`, default true. Off: only step 2. docs/api.md says what is sent to the AI provider: the item's text, and the names, origins and descriptions of candidate repositories.

## Part 2: the apps (macOS, GNOME, KDE)

- New agent and "Send to agent": the repository field (in "Send to agent", only for **Repo + worktree**) fills in from `workspace.suggest`, at once for an inbox item, and for typed text when typing pauses for 1.5 s and it has at least 20 characters. "Finding the right repository…" beside the field, which stays usable; Create never waits. A choice of the owner is never overwritten.
- Under the field: the reason, in plain text. Low confidence or none: nothing is filled in, "Not sure which repository this needs", with the candidates as a hint.
- Settings, General has the switch, with what is sent. It is called **Suggest the repository an agent needs** on KDE and **Suggest the repository for a new agent** on macOS and GNOME.
- An OpenCode agent does not change this: OpenCode cannot answer the short question, so Claude Code or Codex makes the call.
