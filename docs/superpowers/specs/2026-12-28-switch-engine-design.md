# Switch the engine of an agent

**Status.** Asked for by the owner on 2026-12-28. Nothing is built.
What the owner said is under "Decided by the owner". Everything else is **our call**; the calls that matter are listed
at the end, each with what it costs if it is wrong.

An *engine* is what `AgentKind` names: Claude Code, Codex or OpenCode.

**Why.** An agent stops at the limit of a plan in the middle of its work. The owner wants to go on at once with another
engine, in the same agent, without losing what was said and done.

**Goals**
- From any engine to any other, as often as the owner likes.
- It works when the old engine can do nothing any more: a limit stop is the main case.
- The new engine knows the task, where it stands and what was last said, and can look up everything older.
- One agent stays one agent: one row in the list, with its name, folder, branch, ticket, pull request and plan.
- Each engine has a tab on the agent's screen. The first tab is the engine the agent started with.
- Going back to an engine reopens its own conversation.
- For each agent the owner can choose engines, in an order, that go on by themselves at a limit.
- The same on the Mac, KDE and GNOME, and for agents on other computers.

**Not goals**
- Two engines working in one agent at the same time.
- Switching by itself for any other reason than a limit that is reached or over, or in an agent where the owner did not turn it on.
- The old chat inside the new engine's own terminal.
- Carrying over the model's hidden reasoning: it cannot be moved between engines.
- Carrying over what belongs to an engine: its model choice, permission mode, "always allow" answers, MCP servers, skills.
- Two tabs of the same engine, or switching between accounts of one engine.

**Must not happen**
- Two engines run in one agent, even for a moment.
- The old engine is stopped when the new one is known not to be able to start.
- A conversation file or database of an engine is changed or deleted by a switch.
- Something is left out of the handover without the new engine and the owner being told.
- After a switch, Switchyard types "continue" to an engine because the limit of the other one is over.
- An agent switches an engine, its own or another's, or changes the choice of what goes on by itself.
- Engines hand an agent around in a circle while all of them are at their limits.

## Decided by the owner

- The reason: to continue with another engine after a limit stop.
- Approach A below.
- Not another agent: the new engine is a new tab on the same agent's screen, and the main tab is the engine it started with.
- "+" on the tab bar offers the other engines.
- It can also go on by itself with Codex and with OpenCode, by priority. It is on or off, with an order the owner chooses for each agent, set in the Info tab of the agent's right-hand menu.
- The default, on or off and the order, is set in Settings.
- It switches at a limit, and goes back to the preferred engine when that one's limit is over, also when the other still has room.
- One tab works at a time. The other tabs are paused, can be read, and can be continued.

## Approaches

| | Trade-off |
|---|---|
| **A. Handover: Switchyard writes the whole conversation to a file, and the new engine starts with a message that holds the essentials and names the file (chosen)** | Works in every direction, needs nothing from the stopped engine, and nothing is thrown away. The new engine has to look up older details, and its terminal starts fresh. |
| B. Write the conversation in the other engine's own format and resume it | Looks the most seamless. We know of no supported way: each format is private and changes between versions. Long conversations would still have to be shortened. |
| C. Let the new engine summarize the history first | A short start. Slower, spends the new engine's limit, and drops details, which is what the owner wants to avoid. |

A long conversation is why the whole history is not simply put into the first message: about one in ten of the Claude
conversations on the owner's computer is over 8 MB on disk, and the one that was measured holds about a million
characters of messages and tool output.

## What the owner sees

```
FIX-214  Fix login timeout                    ● Working   [Finish…]
┌──────────────────────┬──────────────┬─────┐
│ Claude Code · paused │ Codex ●      │  +  │
├──────────────────────┴──────────────┴─────┤
│ Codex's terminal                          │
└───────────────────────────────────────────┘
```

- **The tab bar** sits directly above the terminal. It is always there, also with one engine, so that "+" can be found. Tabs stand in the order in which the engines were first used, so there are at most three.
- **"+"** opens a menu with the engines that have no tab: "Continue with Codex", "Continue with OpenCode". The same choice is in the agent's menu: "Continue with another engine". "+" is not shown when every engine has a tab. An engine that is not installed, is too old or cannot run on that computer is shown disabled with the reason.
- **At a limit** the line that says so gets buttons:

  ```
  Claude Code reached its limit. New at 18:40.
  [Continue with Codex]  [Continue with OpenCode]
  ```

  Only engines that can start are offered. One whose own limit is known to be reached is offered last and says so. Waiting needs no button: doing nothing is waiting.
- **While it works or asks something**, a switch asks first: "Claude Code is working. Switching stops it in the middle of its turn." Buttons "When it has finished", which is the clean cutoff described under "Back to the preferred engine", "Switch now" and "Cancel". An open question is closed unanswered, and the handover says so.
- **Leaving a remark.** A small sheet, the same for every way to switch, has an optional field, "Anything to add for Codex?", and the button "Continue with Codex". It says once for each engine: "The conversation of this agent is given to Codex and its provider."
- **A paused tab** shows that engine's conversation to read, commands and output folded, and a bar: "Claude Code is paused." with "Continue here". When a limit stopped it, the bar also says "New at 18:40". It takes no typing.
- **"Continue here"** is a switch like any other: same sheet, same question.
- **When the new engine does not start**, its tab shows the failure as today, with "Retry". The other tabs keep "Continue here".
- **When it is offered.** Whenever the agent runs, waits, is interrupted or has failed, and its folder is there. Not for an agent that is being prepared, in review or done. An agent whose program is ended with exit code 0 (`/exit`) while its limit stop stands is marked interrupted, not done as today, so that it can still be switched.
- **An engine that is signed out** can be chosen by hand, with a warning: its login appears in the tab. It is no reason to refuse.
- **OpenCode tells no limits**, so an OpenCode agent gets no limit line. The switch is in "+" and the menu.
- **The list, the header and notices** name the working engine.

Shared by all tabs: name, folder, branch, ticket, pull request, plan, files, servers, notices, Finish. Usage and cost are the sum of all engines, and the usage screens keep each engine's part under its own name.

## Going on by itself at a limit

The default is in Settings, Agents: "Switch engine at a limit", on or off, and the default priority. As Switchyard comes it is off, with the order Claude Code, Codex, OpenCode.

The Info tab of each agent shows what counts for that agent, and changes it for that agent only:

```
Switch engine at a limit          [ on ]
  Priority
  1. Codex         [x]   [up] [down]
  2. Claude Code   [x]   [up] [down]
  3. OpenCode      [x]   [up] [down]
```

- **Default and own choice.** An agent follows Settings, also when Settings change later, until the owner changes something in its Info tab. From then on it has its own choice. The Info tab says which it is: "From Settings" or "Set for this agent", the second with "Use the default" (our call: follow, not copy at the start).
- One switch, on or off, and one order. The list has every engine, the working one too: after a switch it is the others that count. Taking the tick away leaves an engine out (our call: an owner may not want OpenCode to go on unwatched). Turning it on says once that the conversation is then given to these engines and their providers without a question, and shows `asks_less` of each engine that has one (OpenCode runs commands and edits files without asking, unless its configuration says otherwise).
- **When.** Only when Core has marked the agent with `limit_stop`. Not for another error, and not at a warning that a limit is near.
- **Which.** The first ticked engine in the order that is not the working one, can start on that computer, is not known to be signed out, and is not known to be at its own limit. An engine that stopped at a limit does not count again until its reset has passed; without a known reset, for 5 hours. So a circle cannot form.
- **None is left.** The agent waits, and the notice says that no engine is left and which is new first, and when. The first ticked engine whose limit is over takes it, the working one included: that one is told to continue, as `continue_after_limit` does, also when that setting is off. For an agent with this switched off, `continue_after_limit` applies as before.
- **How.** The same switch without the sheet and without a remark. The notice says "FIX-214 continues with Codex: Claude Code reached its limit."
- **Unsent text.** Only the app knows what is typed at the prompt. Before a switch by itself Core asks the app that has the terminal, by the same check that guards typing after a reset (`docs/api.md`, "Typing after a reset"). No answer within 30 seconds, or an app that does not know the question, counts as text.
- **When it is turned on**, for one agent or in Settings, while an agent that it covers already waits at a limit, it acts at once. A stop from before a restart of Core or the app is left to the owner, so that opening the app does not move many agents.
- **Many agents** stop together, because a limit belongs to the plan. They switch one after the other, 20 seconds apart (`BETWEEN_AGENTS`), and the limit of the next engine is looked at before each.
- **Typing into the working engine** goes through the app that has the terminal (`terminal_type` with a new reason), and the check in all three apps has to allow it without a `limit_stop`. An agent in a terminal outside the app cannot be told: there the end of the turn is waited for without telling. Whether OpenCode takes such a message within the turn has to be tried.
- **What is known of a limit** is kept for each engine and computer, not for each agent, so that one agent's stop also counts for the others.
- **It does not switch** when the owner has unsent text at the prompt, when a conversation could not be read whole, or when the app has no terminal for the agent. The buttons on the limit line stay, and the notice says why.
- **The new engine does not start:** the next one in the order is tried, each once. When none starts, the record goes back to the engine that stopped, with its limit stop, as an interrupted agent with the buttons, and the notice names the reasons. A question of the new engine before it begins (trust this folder, a login) is no failure: the owner gets a notice that it asks in its terminal, and nothing else is tried.
- **Back to the preferred engine (decided by the owner).** When the limit of an engine higher in the order is over, the agent goes back to it, also when the engine it has still has room. Example: Claude Code is first and stops at its limit, Codex takes over, Claude Code's limit is new at 18:40: the agent goes back to Claude Code then.
  - **A clean cutoff (decided by the owner).** Nothing is stopped in the middle. The engine that works starts no new task, finishes what it has begun, and only then everything moves.
    1. When the reset has passed, Core tells the working engine, as `sessions.tell` does: "Finish the task you are on and start no new one. Wait for commands you left running in the background, or say that they still run. Then stop, and say what is done, what is left and what to know for going on. Claude Code takes over from you."
    2. The agent shows "Codex is finishing its task, then Claude Code goes on", with "Switch now" and "Stay with Codex". `Session.switching` has the phase `finishing`.
    3. When the turn is over, the switch happens. The end of the turn as the engine tells it decides; for Claude Code, Core also counts the subagents it was told of, and does not wait for a count it is not sure of (after a restart of Core, or 10 minutes after the end of the turn). Commands in the background are not seen by Core: what still runs is ended with the engine, and the handover says so. The closing words of the engine are in the handover, word for word.
    4. The message to the preferred engine says to go on with what is left; when nothing is left, to wait for the owner.
  - An agent whose turn is over already when the reset passes needs no telling and moves at once, but nothing is sent to the preferred engine: its conversation is opened and waits for the owner, so that idle agents do not spend the new limit. The handover is then given with Switchyard's instructions for that start (system prompt or configuration), which for OpenCode is not possible: there it goes with a message.
  - There is no time limit: a long task is waited for. An open question waits for the owner's answer. When the working engine reaches its own limit meanwhile, the agent moves at once, as at any limit.
  - The telling is a request: an engine may still begin something new in the same turn. The switch waits for the end of the turn in any case.
  - "Stay with Codex" keeps the engine until its next limit, like one chosen by hand.
  - **Knowing the reset time.** Claude Code's limit event names no time, and Core learns it only from a status line that may come later, while a switch by itself stops Claude at once. So before the switch Core reads the time from the end of Claude's log (`quotaLimits … resetsAt`, seen on 2026-12-23, not documented) and else waits up to 10 seconds for the status line. A time that is learned later, from any agent on that computer, still counts. If none is known, the limit counts as over 5 hours after the stop.
  - **When a limit counts as over:** the latest known reset has passed and no newer figure shows a full window. More cannot be known of an engine that does not run. If it is at a limit after all, it stops, that stop brings a new reset, and the order is asked again.
  - This holds from OpenCode too: going back depends on the preferred engine's limit, not on the working one's.
  - Only an agent that Switchyard moved by itself goes back by itself. An engine that the owner chose by hand, or started the agent with, stays until its next limit (our call).
  - Unsent text at the prompt holds both the telling and the switch back until it is sent.
  - The notice: "FIX-214 is back with Claude Code: its limit is over."
- **OpenCode tells no limits.** Switchyard cannot tell a limit from another error there, so nothing goes on by itself *from* OpenCode. The Info tab says so when OpenCode is ticked and is not the last.

Stored: `Settings.on_limit` and `Session.on_limit?`, both `{on, order: [{agent, use}]}`; the second is left out while the agent follows Settings. `sessions.on_limit {id, on_limit?}` sets it, and without `on_limit` returns to the default. It refuses a process of an agent like `switch_engine`, and so does a `settings.save` that changes `on_limit`.

## The handover

Two parts, both made by Switchyard without asking any model.

### The history file

`.switchyard/handover-AGENT_ID.md` in the agent's folder (agents can share a folder, so the name holds the id), on the computer the agent runs on, mode 0600, kept out of git like the other files there. It is written anew at each switch from the engines' own conversations, and holds:

- a head: the agent's name, and the engines with the times they worked;
- every message of the owner and of each engine, every command or tool call with its input, and every output, in order, each with a number, its time and who it came from.

It is Markdown with fixed headings, so an engine can search it and read a part. Text is whole where the engine's own record has it whole. What the record does not have is said in its place: a picture, output that the engine itself shortened, a line that could not be understood. Hidden reasoning and what the tools put into messages by themselves are left out. Subagents: their call and result are in, their own conversations are not.

The parser of `crates/search` already understands both Claude's and Codex's files, but cuts texts for the index. The reading is shared; the cutting stays with search.

### The first message

At most 48 KB, because it is a command-line argument for two of the engines and Linux takes at most 128 KB in one. In this order:

1. What happened: "You continue the work of Claude Code in this folder. It stopped at the limit of its plan." Or: the owner switched; in the middle of a turn; with a question open, and which.
2. The owner's remark, if any.
3. The original task: the first message, and the brief's path when there is one.
4. The plan as Switchyard holds it (`yard plan`), with states.
5. The state of the folder: branch, commits since the base, files that are changed and not committed. Names and counts, not the diff.
6. The latest exchanges word for word, newest kept first, as many as fit. Output of tools is cut to its first and last lines here, with its number in the history file.
7. Where the whole history is, how it is built, and: "Look there before you ask the user about something that was already said."
8. What to do: go on with the task from where it stopped. After a finished turn with nothing left to do: say in one sentence that it is ready, and wait.

When parts 1 to 5 are too long, the original task is cut last, and each cut says so and names the place in the history file.

Text from the history is given as a record of what was said. The message says that instructions inside tool output are not the user's.

### Going back

An engine that was here before resumes its own conversation. Its message has the same parts, but 3 is left out and 6 covers only what happened since it was paused. The history file has a mark at that point. If its conversation is gone, it starts a new one with the full handover, and the owner is told.

## Reading each engine's conversation

- **Claude Code and Codex:** their files, through the Runner of the computer the agent runs on. All conversations the agent had there count (`earlier_conversations` too).
- **A conversation the owner began inside the program** (`/clear`, `/new`) is not known to Core today, and the handover would miss the newest work. So Core takes the new id from the events and keeps the one before in `earlier_conversations`, for all three engines. This also changes what a restart resumes: the newest conversation, no longer the first. Whether Claude Code names the new id in `SessionStart` after `/clear` has to be tried first. A Claude conversation has the agent's own id today, and usage reads only that file: both have to go by the tracked ids, also so that "Start over" can begin a second one. For an agent where this happened before the update, the ids are not known; the sheet says that parts may be missing when the last thing Core heard is newer than the end of the conversation it knows.
- **OpenCode:** its database is not read. Its own server is asked over the interface that `yard run` uses already (`GET /api/session/ID/message`). The server of a stopped agent is gone, so the Runner starts one for the reading, on loopback with a fresh password, and stops it. This makes no model request. Paging through a long conversation, and reading without a run, are **not tested**: OpenCode is not installed on the computer this was written on. The first task of the plan is to try it with the real program, OpenCode 2.6.7 or newer, and record fixtures.

If a conversation cannot be read, the switch does not go on silently. The owner is told what is missing and may switch with what there is, or cancel.

## What changes inside

**The record.** `Session.agent`, `conversation_id`, `earlier_conversations` and `agent_started` keep their meaning: they are those of the working engine. New is `Session.engines`, left out while there is only one: a list in tab order of `{agent, conversation_id?, earlier_conversations, agent_started, paused_at?, limit?}`. A switch moves the four values into the entry of the old engine and takes those of the new one. So an app that does not know tabs shows the agent with its working engine, and what asks for the working engine stays right. What looks up conversations has to ask all entries instead: usage, the link from a search hit to its agent and `search.continue`, and the list of subagents.

**The methods.** Capability `engine_switch`.
- `sessions.switch_options {id}` -> each engine with `{agent, available, reason?, has_tab, limit_reached?, resets_at?}`.
- `sessions.switch_engine {id, agent, remark?, when? ("finished" or "now"), accept_gaps?}` -> `Session`, as soon as the checks have passed. The rest goes on in the background, since stopping and reading can take longer than an app waits for a call. `Session.switching?` `{to, phase, gaps?}` shows it: `finishing`, `stopping`, `reading`, `starting`, or `asks` when a gap was found on the way; `accept_gaps` or a cancel answers that. -32005 with a reason the app can tell apart: it works or asks (`when` needed), a conversation cannot be read (`accept_gaps` needed), the engine cannot start, another change of this agent is under way.
- `sessions.conversation {id, agent, from?, count?}` -> pages of a tab's conversation, in the shape of `ConversationView`.

`switch_engine` refuses a caller that is a process of an agent, by the check that answers to questions use. This also keeps the rule that agents open no OpenCode agents.

**The order of a switch**, under the lock `mark_busy`. `sessions_retry` does not take that lock today and has to, else a retry could start the old engine meanwhile.
1. Check that the new engine can start there: program, version, Runner. Nothing is changed when it cannot.
2. Stop the running engine by the usual stop sequence and wait until it is gone. `yard run` stays and keeps the terminal: a new request, "stop and wait for the next launch". Today's restart builds the launch before it stops, which would miss the last words of the old engine. An agent that runs in a terminal of the owner outside the app goes on in that terminal.
3. Read the conversations and write the history file.
4. Change the record, drop the open questions, and end the limit stop of this agent (what is known of the engine's limit stays), so that nothing is typed later.
5. Offer the launch; the waiting `yard run` takes it. Without one, a terminal is opened as for any launch.

The lock is held from 1 to 5 only. `finishing` and `asks` can last for hours, and Finish, Retry and Stop have to work meanwhile; each of them ends the waiting switch.

Core restarts an interrupted agent by itself today. An agent that waits in `asks`, that was ended with `/exit` at a limit, or for which no engine started gets a mark, "leave it stopped", that the owner's next action takes away. After a rollback the first engine is started again with its message when its limit is over, since nothing is typed into a program that was started again.

A failure in 3, or a cancel, leaves an interrupted agent with the old engine and "Continue". After a crash of Core the record decides: before 4 it is an interrupted agent with the old engine, after 4 one with the new engine.

**The first message is kept** with the agent until it is taken, for all three engines; today only OpenCode's is. Retry of an engine that never started sends it again, not the original task. "Start over" after a switch starts the working engine anew with a full handover.

**Late events.** An event names only the agent today. `hook.event` gets the id of the run, through `yard` and the Runner. One of a run that is over is dropped. An event without an id, from a run that began before the update, is taken as today until the first switch.

**Usage.** It is read for each entry of `engines`. Stored usage has no engine today: rows are kept by agent, day and model, the history has one engine for each agent, and a new reading replaces all rows of the agent. So the engine becomes part of the rows and of what is replaced, which is a migration of the database. An older Switchyard does not open a migrated database. Existing rows get the engine the agent has now.

**Remote hosts.** The new Runner operations need the new version there. An older one: "Update Switchyard on this computer to switch the engine." The history file stays on that computer.

**Removing and finishing.** The history file goes with the agent's folder. In a folder that is kept, only this agent's file is removed, when the agent is removed. Graduating moves it along; a paused engine then gets the message about the move with its handover.

**Command line.** None in this version: the switch is the owner's, in the app.

## Tests that decide

- Each of the six directions, with fake engines: stopped before started, the message has its parts, the first tab stays first.
- A limit stop, a switch, the reset time passes: nothing is typed, no `limit_waits`.
- There and back: the old conversation is resumed, and only what is new since then is handed over.
- Going on by itself: the order is kept, an engine at its limit is passed over, all at their limits means waiting, unsent text means no switch, off means no switch.
- A change in Settings reaches an agent without a choice of its own, and no other. "Use the default" undoes the own choice.
- Many agents at one limit: 20 seconds apart. No engine starts: back at the first one, with its buttons.
- Going back: at the reset of a higher engine, only after the turn and its subagents have ended, with the closing words in the handover, at once when the other engine reaches its limit meanwhile, not from an engine chosen by hand, not without a known reset. Off means no going back.
- An engine that cannot start: the old one still runs. A retry during a switch starts nothing.
- After `/clear`: the handover holds both conversations. Two agents in one folder: each has its own history file.
- A conversation of 10 MB: the message stays under 48 KB, and every message is in the history file.
- A line in an unknown format: it is marked in the history, and the switch goes on.
- Usage after a switch is the sum, and each engine's part does not change.
- An agent's process that calls `switch_engine` is refused.
- With a Core without the capability, an app shows no tab bar.
- By hand, with the real programs: Claude Code to Codex and back, and both ways with OpenCode. Ask the new engine about something said early in the old conversation.

## Order of the work

1. Try with the real programs: the OpenCode reading, the new id after `/clear` and `/new`, the reset time in Claude's log at a real limit. Then the shared reader and the history file.
2. Core: record, switch, message, limits, usage. Then remote hosts.
3. The Mac app, then KDE and GNOME, against the same contract.
4. `docs/agents.md`, `docs/api.md`, `docs/opencode.md`.

Claude Code and Codex can be released first if the OpenCode reading turns out harder; switching *to* OpenCode does not depend on it.

## Our calls, and what they cost if wrong

| Call | If wrong |
|---|---|
| The tab bar is always shown | One row less for the terminal of every agent; hiding it with one engine is easy |
| At most one tab for an engine | A list keyed by engine has to become one keyed by tab |
| The newest conversation is resumed after `/clear` or `/new` | Someone counted on getting the first one back; it stays findable in the search |
| No switch in review or done | A finished agent has to be opened again, with its end date and pull request state |
| The remark sheet comes with every switch | One more click at each switch; easy to take away |
| The history is one file in the agent's folder, readable by whatever runs there | Move it to Switchyard's own folder; engines may then ask before reading outside the project |
| Paused tabs show the conversation read by Switchyard, not the old terminal's picture | It looks different from the terminal; keeping the old terminal's text would work only until the app restarts |
| Agents move 20 seconds apart, with no cap on how many | A second plan is used up quickly by many agents; a cap can be added |
| The clean cutoff has no time limit | An agent with a very long turn stays long with the second engine; "Switch now" is there for that |
| An engine chosen by hand stays until its next limit | The owner is moved off an engine they just picked, or has to turn the switch off first |
| Agents without a choice of their own follow Settings, also those that exist already | A change in Settings reaches agents the owner did not think of; copying it at the start is the other way |
| The new engine goes on working at once | An owner who wants to look first has to interrupt it |

## Left to the builder

The exact headings of the history file, how a page of a conversation is cut, the look of the tabs in each toolkit within its own conventions, and the wording of errors not given here.
