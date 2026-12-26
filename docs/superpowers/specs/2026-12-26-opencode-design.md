# OpenCode as a third agent

**Status.** Chosen by the owner on 2026-12-26. Reviewed against the code and OpenCode's pages on 2026-12-26; what
the review changed is under "Review". Nothing is built. Plan: `docs/superpowers/plans/2026-12-26-opencode.md`. It
begins with a trial of one day with the real program; what the trial finds can still end this design. The trial
ran on 2026-12-26 and did not end it: see "The trial" and "What this changes above" under "Facts".

**Why.** Switchyard runs Claude Code and Codex. Each is tied to one company's models. OpenCode is an open agent (MIT)
for models of many providers, also local ones. The owner gets a third choice in "Start agent", with state,
questions and cost where the other two have them.

**Goals**
- An OpenCode agent starts, stops, comes back and continues like the others, here and on a host.
- Its row says working, waiting, asking or ended, from what OpenCode says, not from the screen.
- A permission is answered in the app. A question (a form) is shown, and answered in the agent's terminal at first.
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

| OpenCode (`type`; the session is `data.sessionID`) | Core hears |
|---|---|
| `session.created` without `data.parentID` | `SessionStart` |
| `session.execution.started` | `UserPromptSubmit` |
| `session.tool.called` (`data.id`, `data.input`; the tool's name is in `session.tool.input.started`); `session.tool.success`, `session.tool.failed` | `PreToolUse`; `PostToolUse`, `PostToolUseFailure` |
| `permission.asked` (`data.id`) | `PermissionRequest` |
| `form.created` (`data.form.sessionID`) | `Notification`, type `elicitation_dialog`: "asks in its terminal" |
| `permission.replied` (`data.requestID`, `data.reply`), `form.replied`, `form.cancelled` (`data.id`) | the question is over |
| `session.execution.succeeded`, `.failed`, `.interrupted` of a session | every question still open for that session is over |
| `session.execution.succeeded` | `Stop`, with the text of the last `session.text.ended` |
| `session.execution.failed` (`data.error`), `session.execution.interrupted` (`data.reason`) | `StopFailure`, `Interrupt` |
| `session.created` with `data.parentID`, and that session's `session.execution.*` | `SubagentStart`, `SubagentStop` |
| `session.usage.updated` (`data.tokens`, `data.cost`); the model is from `session.step.started` | `Usage` (new): the session's totals of tokens and cost |

The fields were recorded from 2.6.7 (`crates/yard/tests/fixtures/opencode/`). `session.idle` is in the API's list
and was never sent. A child session works in the background: its parent's turn succeeds while the child still
runs or asks, so the agent is idle only when no session of its server runs or asks.

The stream is "volatile by contract": a slow reader is cut off, and what happens while it is away is not sent
again. So after every new connection `yard run` asks for the present state (`GET /api/session/active`, and the
open requests in `GET /api/session/ID/permission`), and tells Core what it missed.

6. **Answers.** For `PermissionRequest` Core gives the id of the question to a kind whose ability `answers` is
   `hook` (Claude) or `api` (OpenCode). `yard run` waits with `hook.answer`, as Claude's hook does. For `api`
   kinds the answer is `{reply}`, not Claude's hook text: Allow is `once`, Deny is `reject`. `yard run` posts it.
   The app has no "Always allow" today, for any agent; `always` is given in the terminal. An answer given on the
   screen comes back as `permission.replied`; `yard run` then ends its wait (`hook.answer` with `over`), which
   closes the question in the app.
7. **Stopping.** The screen first, by the present sequence; then the server, SIGTERM and after 3 s SIGKILL. The
   server is a child of `yard run` in a process group of its own, ends with it (`PR_SET_PDEATHSIG` on Linux), and
   has the session's id in its environment, so Core's search for leftovers finds it as it finds any other.
8. **Coming back** is the same start: `--session ID` continues.

**How `yard run` is told.** Core cannot write the port or the password into the launch, so `Launch` gains
`helper?: {kind: "opencode_server", argv}`: the server's command without the port. `yard run` adds `--port N`,
and `--server URL` to the screen's command. A `yard` that does not know `helper` would start the screen alone,
against the owner's shared server. So Core offers an OpenCode launch on a host only when the Runner there is new
enough, and says otherwise "Update Switchyard on this computer to use OpenCode."

**The session's id.** When OpenCode refuses Switchyard's id, `yard run` makes a session (`POST /api/session`)
before it starts the screen. Core learns the id as it learns Codex's: from `session_id` of `SessionStart`.

Core gets one new idea: what an agent kind can do. `agents.kinds` answers for each kind its wire name, shown name,
program name, rules file, and abilities (`answers`: `hook`, `api` or `keys`; `steps`; `limits`; `search`;
`reads_known`; `remote_control`; `short_questions`; `instructions`). Core's branches on Claude and Codex ask that
table. The apps take from it the names, and what to offer, in the places where an agent is chosen or shown: the
start form, a template, the agent's row and page, Settings, Usage. Pages of features OpenCode does not have at
first (Limits, Search, Skills, the files of the AI tools) keep their two.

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
- A question of OpenCode (a form) is answered in its terminal, not in the app. Pictures added to the first
  message are not passed on.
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
- `Settings.opencode_path`, `Host.opencode_path`. `hosts.check` answers three programs. On the link, `CheckClis`
  gains `opencode?`; a Runner that does not know it answers two, and the third row says "Update Switchyard on this
  computer".
- `CliCheck` gains `providers?: string[]` and `too_old?: bool`.
- `Launch` gains `helper?`, as above. `hook.answer` answers `{reply}` for a kind that is answered by API.
- `hook.event` takes `Usage`, which carries totals, so that one that is lost or sent twice does no harm. Core
  keeps the last totals of a session and model in a small table of its own, `agent_usage_seen`, and adds the
  growth to the day in the tables usage has today (`usage`, `usage_models`). The usage reports are not changed.
  `reasoning` tokens count as output.
- `Session.conversation_id` is OpenCode's session id.

**An older version** cannot read `opencode` in a session. The release notes say: finish OpenCode agents before
going back.

## Safety

- The server listens on loopback with HTTP Basic; the user name is always `opencode`. The password keeps other
  users of the computer out. It is no barrier against the owner's own programs, which can read the environment
  of `yard run`'s children. Nor is it one against the agent: its commands run in the server and very likely see
  `OPENCODE_PASSWORD`, so an agent that wanted to could answer its own permission request. The same is true of
  OpenCode without Switchyard. A permission of OpenCode is therefore a question to the owner and not a wall; the
  owner's page says this, and the trial records whether the variable reaches the commands.
- The server's output is not kept: it goes nowhere but a last piece in memory, shown when the server fails.
- The password goes to the two children by environment only, and tests look for it in every log.
- Event texts are words from outside: capped and fenced, like hook payloads today.
- Switchyard decides nothing. It posts only the answer the owner clicked.
- OpenCode's server page puts the event stream and the permission routes under the headings "Experimental event
  stream routes" and "Experimental permission routes", though their paths are not under `/api/experimental/`.
  Switchyard's state and answers rest on both, so they can change in any release. What guards the owner: the
  version tried is kept in the code and the check row says when the installed one is newer; every reading of an
  event is lenient, and an event that cannot be read is dropped and counted; when nothing can be read, the banner
  of "Failures" appears and the agent goes on in its terminal. Paths under `/api/experimental/` are not used.

## Failures

| What happens | What the owner sees |
|---|---|
| `opencode` missing | "opencode was not found on this host. Install it, then retry.", with the install command to copy |
| Version 1 | "This is OpenCode 1. Switchyard needs OpenCode 2." |
| The server does not answer in 15 s | The agent starts in the terminal alone, with `--standalone` (a server of its own inside the screen, so that its commands still get the session's environment). Banner: "Switchyard cannot see what this agent does. It runs; answer it in its terminal." |
| The events stop | Tried again every 5 s; `GET /api/session/active` and the open permission requests settle the state. After 30 s the same banner. |
| The Runner of a host is older than this | "Update Switchyard on this computer to use OpenCode." Nothing is started there. |
| No provider connected | The check row: "No provider connected. Run `opencode auth login`." Start is still allowed. |
| The server dies | The screen ends; the agent is "interrupted" and comes back, as after a crash. |
| A newer major version | The check row: "Tried with OpenCode 2. This is 3; some of its state may be missing." |

## Tests

- **A stand-in for OpenCode**: a small program that answers `/api/info`, sends recorded events and takes replies,
  and a fake `opencode` for the pty. With it: every row of the event table; the two answers; an answer on the
  screen; a stream that was cut and what is asked after it; events that stop; a server that never starts; usage across midnight and a resume; a child session;
  stopping in order, nothing left behind.
- **The password** is in no log, no message to Core and no command line.
- **The kinds table**: every list of agents has three; an app shows and starts a kind it does not know.
- **The real `opencode`**, in a throwaway container with a home of its own, with a local stand-in for the model
  provider (a small server that speaks the provider's protocol and gives scripted answers): one turn, one
  permission, one resume. No real account, no key, and no way out of the container's network after the image is
  built. It is first the trial, and then stays as a test that is run by hand and nightly.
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

This table is the first sketch. The plan cuts the tasks again, so that no file is in two of them, and puts the
trial first.

**A fourth agent after this.** With hooks or events: one launch, one translation, one check, one usage reader, an
icon; about tasks 4 and 6 again, nothing in the apps. Without either it is approach C: cheap and poor. Limits,
search and steps stay work of their own for each agent, because each tool keeps them elsewhere.

## Calls we made

- A private server for each agent. If wrong: more memory than the owner likes.
- No plugin. If wrong: the translation moves into one later.
- OpenCode's cost figures, not our price table. If wrong: the three agents are not counted alike.
- The first version without limits, search, steps and the workers diagram. If wrong: the owner uses OpenCode less.
- No model chooser in the start form: the owner's OpenCode default applies.
- Provider keys stay OpenCode's job.

## Review (2026-12-26)

The owner's answers: one private server for each agent; the first version without limits, search, steps and the
workers diagram; provider keys stay OpenCode's job. Changed by the review, all our call:

- **The trial comes first and can stop the work.** One day, the real OpenCode 2.6 in a container, a stand-in for
  the provider. It stops the work if the screen cannot be joined to a server we started, if no event tells the
  end of a turn, or if two servers on one database lose data and `OPENCODE_DB` for each agent loses the owner's
  provider logins.
- **The event and permission routes are experimental**, by OpenCode's own headings. The design said otherwise.
- **The stream forgets**: after a new connection the state is asked for.
- **Events**: a tool ends with `session.tool.success` or `.failed`; a turn with `session.execution.*`.
- **Forms are not answered in the app at first.** Their shape is unknown, and a wrong answer to a form is worse
  than a look at the terminal. The agent shows "asks in its terminal". If wrong: one more click for the owner.
- **No "Always allow"** in the app: the contract has none for any agent.
- **`Launch.helper`** and the refusal for an older Runner; `--standalone` when the server fails.
- **The password is no wall against the agent itself.**
- **Usage goes into the tables that exist**; one small table for the last totals.
- **The apps change only where an agent is chosen or shown.** If wrong: a fourth agent costs some app work.
- **Pictures** attached to a first message are not passed to OpenCode at first; the start form says so.
- **Order of landing.** The part that makes the code general changes no behaviour and needs nothing from the
  trial. It lands first, before the Core work of the four other features, which then add their lines to code
  that is already general. Reasons and the order of the rest are in the plan, "Order of landing".

## Facts

Read on 2026-12-26:
- https://github.com/anomalyco/opencode and its releases; https://github.com/opencode-ai/opencode (archived).
- https://opencode.ai/docs/ and its pages `migrate-v1`, `server` (214 operations), `cli/web` (`serve`,
  `OPENCODE_PASSWORD`, Basic), `cli/providers`, `permissions`, `agents`, `instructions`, `models`, `build/plugins`,
  `troubleshooting`.
- Read again by the review: the releases page (2.6.7 of 22 December is "Latest"); `cli` (`--server`,
  `--standalone` "with a private server", `OPENCODE_DB`); `cli/web` (the user name is always `opencode`; without
  `OPENCODE_PASSWORD` a new password at every start; loopback by default); `server` (`GET /api/event` with
  `types`, first event `server.connected`, "Volatile by contract: a slow consumer overflows and fails the stream,
  and events during disconnection are missed"; the two experimental headings; `GET /api/session/active`;
  `POST /api/session/ID/permission/REQUEST/reply`; `POST /api/session/ID/form/FORM/reply`; the names of the
  events). `TokenUsage.Info` is `{input, output, reasoning, cache}`.
- `packages/cli/src/commands/commands.ts` and `session-target.ts`, branch `dev`: the flags, and that `--session`
  creates a session with the given id.

### The trial (2026-12-26)

OpenCode 2.6.7 (`opencode-linux-x64`, checked by checksum) in a container without network, against a stand-in
for the provider: `scripts/opencode-real.sh`. Result: none of the three reasons to stop holds.

1. **The screen joins our server.** `opencode --server URL --session ID` takes `OPENCODE_PASSWORD` from the
   environment, creates the session with that id, and shows turns, permissions and forms. A wrong password ends
   it with "rejected the password". Without `--prompt` the session does not exist until the first message.
   **`--prompt` is not safe:** on a new data folder the first message was addressed to OpenCode's own hosted
   free model (`opencode/big-pickle`, "Big Pickle") and not to the configured one in 1 of 10 to 16 of 20 starts
   (4 of 20 on a folder that was kept). The container has no network, so nothing left it.
   **The order `yard run` is to use is safe:** 20 starts, each on no data: session and first message by API, then
   the screen without `--prompt`, a second message typed at once; a new server and screen, and a message that
   starts a child. Every assistant message of parents and children was `trial/scripted`. But **after a resume, a
   message typed the moment the screen looked ready was not sent** in 17 and 18 of 20 starts (two runs): the text stayed in the
   input box until Enter was pressed again.
2. **A turn ends** with `session.execution.succeeded`, `.failed` or `.interrupted` (`reason: "user"`), always
   while the server lives. A provider that cannot be reached: 10 `session.retry.scheduled`, then `.failed` after
   85 to 90 s. A server that is stopped or killed sends no end. `session.idle` was never sent. "Always" rests on
   the cases tried: a child that fails and a compaction were not among them.
3. **Permission.** `permission.asked` has `{id, sessionID, action, resources, save, source{type, messageID,
   id}}`. The reply is `POST .../permission/ID/reply` with `{"decision": "once"|"always"|"reject",
   "message"?}`, answered 204; `{"reply": ...}` is refused (400); a second reply is 404. The event
   `permission.replied` does say `reply`. A reply by API closes the screen's dialog; a reply on the screen sends
   the event and empties the list. `reject` without a message ends the turn as `interrupted`; with a message the
   turn goes on. A turn that is interrupted drops its request with no `permission.replied`.
4. **Ids.** `--session` and `POST /api/session` take any id that begins with `ses` (`ses_` and a UUID works) and
   refuse others. A second `POST` with the same id answers the same session.
5. **Two servers on one database** ran 15 turns each side by side: both conversations whole, readable from
   either, no lock error, and neither stream names the other's session. What is running and what asks is known
   only to its own server. These runs were plain turns without tool calls. On a database that already holds
   data, 10 rounds of two started at once: 20 of 20 servers came up and each ran a turn. On a new database one
   of the two ends in 2 to 6 rounds of 10 while it migrates, with `SQLiteError: table 'account_state' already
   exists`. `OPENCODE_DB` for each agent loses the stored logins.
6. **Tools and children.** `session.tool.called` `{id, input, executed}`, `.success` `{id, content, metadata}`,
   `.failed` `{id, error{type, message}}`. A child's `session.created` has `parentID`; its other events do not.
   It ends with its own `session.execution.*`, and the parent then gets a synthetic message and runs again.
   `GET /api/session/PARENT/permission` does not list the child's request, and an interrupt of the parent does
   not stop the child.
7. **Usage** (`session.usage.updated`) is the running total of one session, not growth, without the children and
   without a model's name (`session.step.started` has it). `output` leaves out `reasoning`; `input` leaves out
   the cached part. It includes the title's request and can arrive after the turn's end. `cost` is in dollars,
   computed from the model's prices; 0 for a model without prices. A new server answers the same totals and the
   next turn adds to them.
8. **Forms.** `form.created` `{form{id, sessionID, title, metadata{kind, tool}, fields[{key, title,
   description, type, options[{value, label, description}], custom}]}}`; reply `{"answer": {"q0": "Blue"}}`,
   cancel by `DELETE`. Both work by API and a reply shows on the screen, so forms can be answered in the app later.
9. **The agent's commands see `OPENCODE_PASSWORD`** and the server's other variables, not those of the screen.
   With the password, `GET /api/credential` hands out the stored provider keys in clear (as `opencode auth
   export` does for the same user without it).
10. `--standalone` takes `--session` and `--prompt`; its server (`serve --stdio`) ends with the screen.
    `--version` prints `opencode v2.6.7`. `auth list --format json` gives `[{id, name, connections[{type: "env",
    name} | {type: "credential", id, label, method}]}]`. **Without `--standalone` or `--server` it starts the
    background service and leaves it running.** A provider written in the configuration with its own key (also a
    local model) is not listed.
11. One server: answers after 0.2 to 0.85 s; 133 MB idle, about 265 MB after a turn (PSS). Five: 0.55 to 0.9 s;
    about 950 MB together after a turn. The screen: about 130 MB more.
12. SIGTERM ends the server within 0.2 s, also while a command runs, and the command with it; SIGKILL too in
    this trial. Commands have a process group of their own. No event is sent; the session then has no `outcome`,
    and a restarted server does not take the turn up again.

13. **Configuration by environment**, for the private server alone: `OPENCODE_CONFIG_CONTENT` (JSON) and
    `OPENCODE_CONFIG` (a file, tried only for `model`) are **added** to the owner's configuration, which stays
    unchanged on disk. For `model` the added one wins; a provider of its own is added; an added `permissions`
    rule comes after the owner's, so an added `allow` overrode the owner's `ask`. `OPENCODE_CONFIG_DIR`
    **replaces** the owner's folder: provider and `ask` were gone and the message went to `opencode/big-pickle`.
    The agent's commands see these variables like the server's others.

Also seen: **the screen does not end when the server dies**; it says "Connection lost" until a server answers on
the same port with the same password, and then goes on. `/new` on the screen makes another session on the same
server. The first event of a connection is `server.connected`. `types` is given once for each kind
(`types=a&types=b`; a comma does not work). After a cut stream nothing is sent again; `/api/session/active`, the
session's `/permission` and `/form`, and `GET /api/session/ID` (`outcome`, `time.idle`) tell the state.
`GET /api/permission/request` and `/api/form` without a location list only the server's own folder.

### What this changes above

Read "How it works" and the rest with these; the plan's Tasks 10 to 13 are to be adjusted:

- `yard run` makes the session (`POST /api/session`) with Switchyard's id, sends the first message by API after
  it has subscribed, and starts the screen without `--prompt`. The fallback with `--standalone` cannot do that:
  it starts without a first message, or the owner is told that another model may get it.
- The reply's body is `{decision}`.
- `yard run` watches the server and stops the screen when it dies; only then is the agent "interrupted".
- State is kept over all sessions of the server: the agent's, its children, and any made by `/new`. After a new
  connection: `active`, then for each known and active session its open requests; children by
  `GET /api/session?parentID=`.
- A first start that fails on the database is tried once more.
- Whatever types into the screen right after it opens has to see that the message arrived.
- The check runs `opencode auth list --format json --standalone`, and an empty list is not "no provider".
- The owner's page says that the agent can read the stored provider keys through its own server.

**Not verified.** Whether `--prompt` also misses a built-in provider with a stored login (only a provider of
the configuration was tried); why it does; why a message typed at once after a resume stays unsent, and how long
one has to wait. Whether every turn ends when a child fails or during a compaction. Two servers side by side
with tool calls. A slow consumer whose stream overflows (the stream was cut by hand).
`always` as a decision. Usage after a compaction or a fork. Events of todos. A subscription's cost. A form with
other field types than a string with options. An upgrade of the database by two servers at once. macOS, ARM64
and a remote host. A real provider.
