# OpenCode as a third agent

**Status.** Chosen by the owner on 2026-12-26. Nothing is built. All of it is a proposal; our calls are at the end.

**Why.** Switchyard runs Claude Code and Codex. Each is tied to one company's models. OpenCode is an open agent (MIT)
for models of many providers, also local ones. The owner gets a third choice in "Start agent", with state,
questions and cost where the other two have them.

**Goals**
- An OpenCode agent starts, stops, comes back and continues like the others, here and on a host.
- Its row says working, waiting, asking or ended, from what OpenCode says, not from the screen.
- A permission or a question is answered in the app.
- Tokens and cost of every agent, as OpenCode counts them.
- The code stops assuming two agents, so that a fourth is small.

**Not goals, at first.** Limits of plans. Search in its conversations. Steps. The workers diagram. Its skills and
plugins in the Skills page. OpenCode for Switchyard's own short questions (ticket check, repository suggestion,
digest). Remote control. Storing or reading a provider's key. Installing OpenCode. OpenCode 1. OpenCode Desktop.

**Must not happen**
- Switchyard writes the owner's OpenCode configuration, or a plugin into it or into a repository.
- The password of an agent's server in a file, a log, a command line or a message to Core.
- A server that listens on anything but loopback.
- A provider's key read from OpenCode's database.

## Which OpenCode

One live project has the name: `anomalyco/opencode` (`sst/opencode` leads there), MIT, version 2.6.7 of
2026-12-22. `opencode-ai/opencode` was archived on 2025-09-18 and goes on as Crush. Version 2 broke with version 1:
new server API, new plugin API, new configuration keys. Switchyard supports 2.x only.

In version 2 the terminal screen is a client. A server runs the model, the tools and the shell commands, keeps the
sessions in SQLite, and tells everything as events. By default all screens share one background server.

## Where Switchyard knows its agent today

`AgentKind` is a closed list of two. Outside tests, `AgentKind::Codex` is named about 100 times in 25 files of the
crates; "codex" is in 49 files of the crates, 41 of KDE, 34 of GNOME, 20 of macOS.

| Place (code) | Claude Code | Codex | OpenCode 2.6 offers | Missing or worse |
|---|---|---|---|---|
| Start, continue (`workspace/launch.rs`, `engine/sessions.rs`) | `--session-id`, `--resume` | `codex resume ID`; id learned from a hook | `--session ID` continues, or creates with that id; `--prompt` | The screen takes no `--model` |
| State (`workspace/reporting.rs`, `engine/hooks.rs`) | Hooks by `--settings` | Hooks by `-c`, with trust hashes | `GET /api/event`, about 120 event kinds; `GET /api/session/active` | No hook by command line |
| Questions, approvals (`engine/questions.rs`) | The hook waits and gives the answer | Keys typed into the dialog | `permission.asked`; reply `once`, `always`, `reject`. Questions are forms, with a reply call | It asks seldom: by default nearly all is allowed |
| Told text (`LaunchSpec.instructions`) | `--append-system-prompt` | `-c developer_instructions`, when the owner has none | Only `instructions` in the configuration | Goes at the head of the first message |
| Usage, cost (`crates/usage`) | Transcripts; our prices | Logs; our prices | `cost` and `tokens` of a session and of a message; `session.usage.updated`; `opencode stats --json` | Cost is OpenCode's figure, not what a subscription costs |
| Limits (`engine/limits.rs`) | Status line | Logs | `/api/experimental/usage/limits`: only OpenCode Go and Console budgets | None for other providers |
| Conversations on disk (`crates/search`) | `~/.claude/projects/*.jsonl` | `~/.codex/sessions/**.jsonl` | `~/.local/share/opencode/opencode.db`; `session export`; messages by API | No files to read; the tables are not a contract |
| Subagents (`hooks.rs`, `runner/workers`) | `SubagentStart`, `SubagentStop`; transcripts | Logs | Child sessions, on the same events | Workers diagram needs a reader of its own |
| Plan, steps (`engine/progress.rs`) | Asked for by environment | Asked for by `-c` | Todos are off unless `experimental.todo` is set | No steps |
| Models | The CLI's own | The CLI's own | `provider/model#variant`; `GET /api/model`; `opencode models` | Many, and none without a provider |
| Credentials (`runner/check.rs`) | `claude auth status` | `codex login status` | `opencode auth list --format json`; kept in its database | Not in the key store |
| Version (`check.rs`) | `--version`, the first number | The same | `--version`; `GET /api/info` | Version 1 has the same name |
| On hosts | Found or "Install it, then retry" | The same | The same; x64 with SSE4.2, or ARM64 | Nothing |
| Rules (`workspace/rules.rs`, `tool_files`) | `CLAUDE.md`, `~/.claude` | `AGENTS.md`, `~/.codex` | `AGENTS.md`, `~/.config/opencode`; else `CLAUDE.md` | Nothing |
| Skills, plugins (`crates/extensions`); short questions (`engine/suggest.rs`) | Listed; `claude -p` | Listed; `codex exec` | `GET /api/skill`; `opencode run --format json` | Not used at first |
| Words, icons (three apps) | Fixed in each app | Fixed in each app | | Every list of two |

## Approaches: how Switchyard learns the state

| | Cost |
|---|---|
| **A. The server's events, one private server for each agent (recommended)** | `yard run` starts two programs instead of one, and translates events. Nothing is written into the owner's configuration. Memory for one server per agent. |
| B. A plugin in OpenCode's server | The same events, from inside. It must be written into `opencode.jsonc` or the repository's `.opencode/plugins/`; no way was found to give one for a single start. A TypeScript part to ship, against a plugin API that broke once already. |
| C. The terminal only | A day of work. No state, no questions, no cost. It is the fallback when the server cannot be reached. |

Within A, the shared background server was turned down. An agent's shell commands run in the server, not in the
screen. In a shared server they would not get the session's variables: its credentials and `SWITCHYARD_SESSION_ID`,
by which leftovers are found. It also does not end with the agent, and its password is OpenCode's.

## How it works

`yard run` does this for an OpenCode agent, here and on a host:

1. Picks a free port on 127.0.0.1 and makes a password of 32 random bytes. It lives in memory.
2. Starts `opencode serve --hostname 127.0.0.1 --port N` in the agent's folder, with the session's environment and
   `OPENCODE_PASSWORD`. Waits for `GET /api/info`, at most 15 s.
3. Subscribes to `GET /api/event` with `types` set to the kinds it needs.
4. Starts `opencode --server http://127.0.0.1:N --session ID` on the pty, with `--prompt` at a first start.
5. Sends Core each event as `hook.event`, under the names Core already knows:

| OpenCode | Core hears |
|---|---|
| `session.created` (top) | `SessionStart` |
| `session.execution.started` | `UserPromptSubmit` |
| `session.tool.called` and its end | `PreToolUse`, `PostToolUse` |
| `permission.asked` | `PermissionRequest` |
| `form.created` | `PermissionRequest`, kind question |
| `permission.replied`, `form.replied`, `form.cancelled` | the question is over |
| `session.idle` | `Stop`, with the last text |
| `session.created` with a parent, and that one's `session.idle` | `SubagentStart`, `SubagentStop` |
| `session.usage.updated` | `Usage` (new): tokens, cost, model |

6. **Answers.** For `PermissionRequest` Core gives the id of the question, as it does for Claude. `yard run` waits
   for the owner's answer as Claude's hook does, then posts it: Allow is `once`, Always allow is `always`, Deny is
   `reject`. An answer given on the screen comes back as `permission.replied` and closes the question in the app.
7. **Stopping.** The screen first, by the present sequence; then the server, SIGTERM and after 3 s SIGKILL.
8. **Coming back** is the same start: `--session ID` continues.

Core gets one new idea: what an agent kind can do. `agents.kinds` answers for each kind its wire name, shown name,
program name, rules file, and abilities (`answers`: `hook`, `api` or `keys`; `steps`; `limits`; `search`;
`reads_known`; `remote_control`; `short_questions`; `instructions`). Core's branches on Claude and Codex ask that
table. The apps take names and features from it.

## What the owner sees

**Start agent**

```
 Agent     ( Claude Code )  ( Codex )  ( OpenCode )
 OpenCode uses its own default model: anthropic/claude-sonnet-5-5
 Not yet for OpenCode: limits, search, steps.
```

**Settings, Agents** (side menu as today): a third row.

```
 OpenCode    /home/me/.opencode/bin/opencode    2.6.7     [Change]
             2 providers connected: anthropic, openrouter
```

**The agent's row and page** are the same, with the session's model in the header. Cost has the note "As OpenCode
counts it." The Limits page says: "OpenCode does not tell the limits of this provider."

**What the owner loses at first with OpenCode**
- No limits: no warning before a plan runs out, no advice which agent has room.
- Search does not find its conversations, and "Teach" does not read them.
- No steps, no progress bar; no workers diagram, only marks in the timeline.
- No remote control from claude.ai.
- Switchyard's own words for the agent are in the first message, where they may be forgotten sooner.
- Cost is OpenCode's figure; for a subscription or a local model it can be 0.
- OpenCode asks less: its default rules allow every tool and ask only before reading `.env` files. The app says
  once, at the first start: "OpenCode runs commands and edits files without asking, unless your OpenCode
  configuration says otherwise." Switchyard never passes `--auto`.

## Accounts and keys of the model providers

**OpenCode's job, and the owner's.** The owner connects providers with `opencode auth login` or `/connect`, on each
computer. OpenCode keeps keys and tokens in its SQLite database, not in the system's key store; the owner's page
says so. Switchyard reads only the names from `opencode auth list --format json`, and shows the login command to
copy. It runs no login.

An owner who wants a key in the key store has that today: a credential binding gives the session a variable such
as `ANTHROPIC_API_KEY`, and the private server reads it. Such a key is in the environment of the agent's commands,
as with every binding.

## Data, contract, storage (all additive)

- `AgentKind` gains `opencode`. Capability `agent_opencode`. `agents.kinds {}` as above.
- `Settings.opencode_path`, `Host.opencode_path`. `hosts.check` answers three programs; `CheckClis` takes a list.
- `CliCheck` gains `providers?: string[]` and `too_old?: bool`.
- `hook.event` takes `Usage`. Core adds each rise to the session's day, in a new table `agent_usage_days`
  (session, day, model, tokens, cost). Usage reports read it for OpenCode, and the logs for the other two.
- `Session.conversation_id` is OpenCode's session id; `POST /api/session` makes one when OpenCode refuses ours.

**An older version** cannot read `opencode` in a session. The release notes say: finish OpenCode agents before
going back.

## Safety

- The server listens on loopback with HTTP Basic. The password keeps other users of the computer out. It is no
  barrier against the owner's own programs, which can read the environment of `yard run`'s children. The owner's
  page says this.
- The password goes to the two children by environment only, and tests look for it in every log.
- Event texts are words from outside: capped and fenced, like hook payloads today.
- Switchyard decides nothing. It posts only the answer the owner clicked.
- Parts of the API are marked experimental. Switchyard uses none of them at first.

## Failures

| What happens | What the owner sees |
|---|---|
| `opencode` missing | "opencode was not found on this host. Install it, then retry.", with the install command to copy |
| Version 1 | "This is OpenCode 1. Switchyard needs OpenCode 2." |
| The server does not answer in 15 s | The agent starts in the terminal alone. Banner: "Switchyard cannot see what this agent does. It runs; answer it in its terminal." |
| The events stop | Tried again every 5 s; `GET /api/session/active` settles the state. After 30 s the same banner. |
| No provider connected | The check row: "No provider connected. Run `opencode auth login`." Start is still allowed. |
| The server dies | The screen ends; the agent is "interrupted" and comes back, as after a crash. |
| A newer major version | The check row: "Tried with OpenCode 2. This is 3; some of its state may be missing." |

## Tests

- **A stand-in for OpenCode**: a small program that answers `/api/info`, sends recorded events and takes replies,
  and a fake `opencode` for the pty. With it: every row of the event table; the three answers; an answer on the
  screen; events that stop; a server that never starts; usage across midnight and a resume; a child session;
  stopping in order, nothing left behind.
- **The password** is in no log, no message to Core and no command line.
- **The kinds table**: every list of agents has three; an app shows and starts a kind it does not know.
- **The real `opencode`**, opt-in like `extensions/tests/real_cli.rs`, with a local stand-in for the provider:
  one turn, one permission, one resume. No real account.
- Each app against its fake Core: start form, settings row, banner, missing features.

**Done when** those pass, and the owner has started an OpenCode agent here and on a host, answered a permission
from the app, quit and found it back, and seen its cost.

## Size

About half of the work makes the code general. It comes first and changes nothing the owner sees.

| | Task | Shares files with |
|---|---|---|
| 1 | `proto`: the kind, `agents.kinds`, settings, `CliCheck`, `Usage` | every other design (`model.rs`, `rpc.rs`) |
| 2 | Core: lists of two become the table (`programs`, `admin`, `limits`, `teach`, `ext`, `suggest`, `search`, `rules`, `tool_files`) | agent servers (`sessions.rs`) |
| 3 | The stand-in for OpenCode | none |
| 4 | `yard run`: server, events, answers, stopping | agent servers (`yard/commands.rs`, the run) |
| 5 | Core: `hooks.rs`, `questions.rs` by ability; the `Usage` table and reports | none |
| 6 | Runner: check, launch on a host | agent servers (`ops.rs`, `check.rs`) |
| 7–9 | KDE, GNOME, macOS: names and features from `agents.kinds`, the third choice, the settings row, the banner, the icon | every design with a settings page; `feat/macos-settings` |
| 10 | The real-CLI test; `api.md`, `design.md`, a page for the owner | docs |

Task 1 first. Then 2, 3 and 7–9 side by side; 4, 5 and 6 after 2 and 3; 10 last.

**A fourth agent after this.** With hooks or events: one launch, one translation, one check, one usage reader, an
icon; about tasks 4 and 6 again, nothing in the apps. Without either it is approach C: cheap and poor. Limits,
search and steps stay work of their own for each agent, because each tool keeps them elsewhere.

## Calls we made

- A private server for each agent. If wrong: more memory than the owner likes.
- No plugin. If wrong: the translation moves into one later.
- OpenCode's cost figures, not our price table. If wrong: the three agents are not counted alike.
- The first version without limits, search and steps. If wrong: the owner uses OpenCode less.
- No model chooser in the start form: the owner's OpenCode default applies.

## Facts

Read on 2026-12-26:
- https://github.com/anomalyco/opencode and its releases; https://github.com/opencode-ai/opencode (archived).
- https://opencode.ai/docs/ and its pages `migrate-v1`, `server` (214 operations), `cli/web` (`serve`,
  `OPENCODE_PASSWORD`, Basic), `cli/providers`, `permissions`, `agents`, `instructions`, `models`, `build/plugins`,
  `troubleshooting`.
- `packages/cli/src/commands/commands.ts` and `session-target.ts`, branch `dev`: the flags, and that `--session`
  creates a session with the given id.

**Not verified.** Nothing was run. So: what `opencode --version` prints; whether the server accepts an id that
Switchyard makes; whether several servers may use one database at once; a server's memory; the fields of
`permission.asked`, `form.created`, `session.tool.called` and `session.usage.updated`, and which event ends a tool
call; that `session.idle` follows every turn, also a failed one; that the screen with `--server` behaves as usual;
whether `auth list` needs a server; the events of todos; whether cost is 0 for subscriptions. Task 3 starts by
recording these from a real OpenCode with a local model.
