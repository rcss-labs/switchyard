# Agents without tmux: the direct terminal

Status: built. This is the design and its reasons; design.md 4.2 is the summary and api.md, "Direct terminal", the contract. Where it compares with tmux, that is what versions up to 0.1.1 did.

## 0. What the owner decided

1. No tmux and no keeper process anywhere: not on the owner's computer, not on remote hosts.
2. The app's terminal shows Claude Code and Codex exactly as the computer's own terminal does.
3. When Switchyard quits, agents are closed correctly; when it comes back they are resumed with the CLI's own conversation (`claude --resume`, `codex resume`). After a crash the same is tried.
4. Remote hosts work with Claude Code and Codex and have the same options as local ones.

Known consequence: an agent runs only while a Switchyard terminal hosts it. Agents stop when Switchyard quits; remote agents also stop when the connection drops, and come back by themselves.

Evidence marks used below: **[V]** verified on 2026-12-22 with the installed CLIs (Claude Code 2.1.355, Codex 0.163.0, macOS, throwaway folders, cheap models); **[D]** from the official documentation or `--help`; **[A]** assumed, a builder must check it before relying on it.

## 1. What was verified

Interactive mode, in a real pty, hook events logged by a script (the test scripts are not part of the repository).

| # | Fact | Mark |
|---|---|---|
| 1 | `claude [options] --resume <id> -- <prompt>` and `codex [options] resume <id> -- <prompt>` start interactively, send the prompt as the first turn and keep the conversation. | [V] both, also in `--help` |
| 2 | Claude, pty closed (SIGHUP) in the middle of a shell command: exits in 0.6 s, kills its running command itself, fires `SessionEnd`. Resume knows the code word, that step 1 finished and step 2 was cut. | [V] |
| 3 | Codex, pty closed (SIGHUP) in the middle of a shell command: exits in 0.1 s, **leaves the running command behind as an orphan**, fires no `SessionEnd`. Resume knows the code word and which steps finished. | [V] |
| 4 | An idle agent ends on SIGTERM in under 1 s (Claude fires `SessionEnd`, Codex fires nothing). | [V] |
| 5 | Headless (earlier test): the conversation survives SIGTERM, SIGHUP and SIGKILL for Claude and SIGTERM for Codex in the middle of a command. Codex after SIGKILL in the middle of a command is **not tested**. | [V] / open |
| 6 | Claude's "Trust this folder?" dialog comes before any hook: no `SessionStart` until it is answered; "No, exit" is preselected. Once a folder is trusted, its subfolders do not ask. Resume in a trusted folder does not ask. | [V] |
| 7 | `SessionStart` fires for both CLIs with `source` `startup` or `resume` and carries the CLI's own session id (this is where Codex's id is first known). | [V] |
| 8 | Claude `PermissionRequest` hook: Claude's own dialog is on screen 0.1 s after the hook starts and **stays answerable while the hook runs**; when the hook answers `allow` 20 s later the dialog closes and the tool runs ("Allowed by PermissionRequest hook"). `Notification`/`permission_prompt` fired 6 s after the dialog appeared. | [V] |
| 9 | Codex `PermissionRequest` hook: while it runs Codex shows "Running hook" and **no dialog**; `allow` after 20 s runs the command. A hook that decides nothing leads to Codex's normal dialog. | [V] / [D] |
| 10 | `Stop` carries `last_assistant_message` for both CLIs. | [V] |
| 11 | Codex `PreToolUse` can only deny or allow, never ask. Codex has `SessionStart`, `SessionEnd`, `Interrupt`, `PermissionRequest`, `Stop`, `UserPromptSubmit`, `Pre/PostToolUse`; no `Notification`, no idle event. | [D] |
| 12 | Claude has `Interrupt` (2.1.335+), `StopFailure`, `Notification` types `permission_prompt`, `idle_prompt`, `elicitation_dialog`. `PermissionRequest` is **not** fired for the sandbox's own network prompt. Hook timeout default 600 s, settable per hook. | [D] |
| 13 | Without `--permission-mode`, the installed Claude ran in auto mode even with `--setting-sources ''`. Core already pins the mode at launch; this must stay. | [V] |

Not verified, and named where it matters: a held `PreToolUse` hook in Codex (the same mechanism as fact 9, but another event); what Claude does to a running `PermissionRequest` hook when the owner answers on screen first; whether a resume with no prompt makes any model request; hidden terminal widgets in libghostty.

## 2. Who starts the process and owns the pty

**Decision: the client's terminal widget owns the pty and runs `yard run <session-id>`. `yard run` asks Core for the launch, starts the CLI as its child on that same pty, and stays its parent for as long as the terminal lives.** Reason: it is the only arrangement with no process between the terminal and the CLI that changes a byte (the CLI draws straight into VTE, Konsole or libghostty), with no process that outlives the terminal, and with one implementation of launch, exit reporting and clean-up instead of one per toolkit.

Why not the alternatives:

- *Core owns the pty and clients show a byte stream*: Core becomes the keeper the owner ruled out, every keystroke takes a second hop, and a Core restart or update kills every agent.
- *The client spawns the CLI itself from an argv and environment that Core returns*: three implementations of signals and clean-up, and Konsole's `startProgram` takes no environment, so secrets would have to go through `env VAR=...` in argv.
- *`yard run` execs the CLI and disappears*: nobody is left to report the exit code, to clean up what the CLI leaves behind (fact 3), or to restart the CLI inside the same terminal.

### 2.1 `yard run`

1. Connects to Core's main socket and calls `runs.claim {session_id, take_over}`. Core answers with a `Launch`: `{run_id, generation, kind: local, argv, env, cwd, stop: StopPlan}` or `{kind: ssh, argv}` for a remote session (section 7). The claim may take up to 45 s (Core may stop another run or ask a host first); after 3 s the terminal says that it is still waiting. The other calls have 10 s.
2. Saves the terminal modes, puts the child in its own process group, makes that group the terminal's foreground group, and execs the CLI with **exactly** the environment Core sent plus a fixed list of terminal variables taken from its own environment (`TERM`, `COLORTERM`, `TERM_PROGRAM`, `TERM_PROGRAM_VERSION`, `TERMINFO`, `LANG`, `LC_*`, `VTE_VERSION`, `KONSOLE_VERSION`, `COLORFGBG`). Reason: the CLI must see the same terminal a shell in that widget would see, and nothing else from the app's environment (no `AWS_*`, no personal tokens).
3. Reports `runs.started {run_id, pid, pgid, process_start_time}`. Keeps the connection open; Core can send `restart` and `stop` on it, `yard run` sends `runs.exited {run_id, exit_code|signal, cause}`.
4. On `restart`: stops the CLI (section 5), restores the terminal modes, leaves the alternate screen, claims the next launch and starts it in the same terminal. The owner sees the CLI end and start again, as if they had typed it.
5. On SIGHUP (the terminal went away), SIGTERM, or `stop`: runs the stop sequence, reports, exits. It does not exit before the clean-up is done.
6. If Core goes away: keeps the CLI running, reconnects with backoff, and calls `runs.adopt {session_id, run_id, generation, pid, process_start_time}`.
7. Never writes the environment, the launch or the prompt to a log or to the terminal.

`yard attach <id>` stays as a name for `yard run <id> --take-over` in the owner's own terminal.

### 2.2 Core stays in charge

Core builds the whole launch from the stored session, as `launch_agent` does today: policy profile, generated Claude settings or Codex profile, sandbox paths, credential helpers, visible environment bindings, project consent, plan gate, approved hosts, resume id, first prompt. The caller sends only a session id. Reason: rights come from what Core stored, so nothing a caller passes can widen them.

| Case | Behaviour |
|---|---|
| Launch and resume | `launch_agent` writes the per-session files, opens the agent socket, stores the `Launch` as *offered* (generation + 1) and sets `Session.terminal = wanted`. Nothing runs until a terminal claims it. |
| Agent created while no terminal is shown | Clients that can host terminals register with `terminals.register {client_id}`. Core picks one host client and sends it `terminal_wanted {session_id}`; the client creates a terminal for it, shown or not, and runs `yard run`. All three apps already keep one terminal per agent alive while the window is closed (macOS and GNOME keep running without a window; KDE hides to the tray when a tray exists, otherwise closing the window is a quit and goes through the quit dialog). |
| No client at all (`yard new` with the app closed) | The session waits with `terminal = wanted` and the text "Starts when Switchyard is open". `yard new` prints that, and that `yard attach <id>` starts it here. |
| Two clients at once | One run per session. A second `runs.claim` gets -32005 with who holds it. With `take_over: true` Core stops the first run correctly, then offers a resume to the second. The first client shows "Open in another window" with "Bring it here". No mirroring (section 9). |
| Client gone, Core alive | The pty closes, `yard run` gets SIGHUP, stops the CLI and reports `cause: terminal_closed`. Core records the interruption (section 6). If another host client is registered, Core sends it `terminal_wanted`. |
| Core restarts under a running agent | The agent keeps running: its parent is `yard run` in the client, not Core. Hooks deny while Core is away (as today, never open). After start Core waits 5 s for `runs.adopt`, recreates the agent socket at the same path (as today) and only then treats sessions without a run as interrupted. A Core update therefore no longer touches agents. |
| Secrets | The environment travels Core to `yard run` over the 0600 socket and into `execve`. Never in argv, never logged: `runs.claim` results are excluded from request logging, and a test asserts it. The first prompt and the resume prompt stay in argv, as today; they are not secrets. |
| An agent must not start itself with other rights | (a) The launch has no caller-supplied content. (b) `runs.claim`, `runs.adopt` and `terminals.register` exist only on the main socket; the per-session agent socket and the Runner's agent socket answer -32003. (c) The sandbox hides the main socket; the hook policy already blocks `yard` administration from an agent, and `yard run`/`yard attach` join that list. (d) Core takes the peer's pid from the socket and refuses the claim when the peer or one of its ancestors is the process of a registered run. (e) A session with a live run cannot be claimed without `take_over`, and `take_over` from inside an agent fails on (d). |
| Consent, plan gate | Unchanged and checked where they are today: before the launch is offered. A session that needs consent gets no offer. |

## 3. State without reading a screen

**Decision: state comes only from hook events and from `yard run`'s process reports. `monitor.rs` stops reading screens; `infer_state`, `detect_prompt`, `input_box_*` and the styled capture are removed.** Reason: every screen pattern broke with a CLI release at some point, and hooks now cover what the screen was read for.

Hooks registered for both CLIs: `SessionStart`, `UserPromptSubmit`, `PreToolUse` (check), `PermissionRequest` (new, held), `PostToolUse`, `Stop`, `Interrupt`, `SessionEnd`. Claude also: `Notification`, `StopFailure`, `PostToolUseFailure`.

| What Core shows | Claude | Codex |
|---|---|---|
| Started, conversation id | `SessionStart` [V] | `SessionStart` [V] |
| Working | `UserPromptSubmit`, `PreToolUse`, `PostToolUse` | same |
| Idle, waiting for the owner | `Stop` [V]; `Interrupt` (Esc) [D]; `StopFailure` (API error, shown with its text) [D] | `Stop` [V]; `Interrupt` [D] |
| Question | `PreToolUse` of `AskUserQuestion`; otherwise a `Stop` whose turn ended with a question is simply "idle" | `Stop` only |
| Approval asked by Switchyard's policy | `hook.check` answered `ask` | `hook.check` answered `ask` |
| Any other permission dialog on screen | `PermissionRequest` at once [V]; `Notification` `permission_prompt` and `elicitation_dialog` after 6 s [D] | `PermissionRequest` [V] |
| Plan ready | `Stop` while planning, text from `last_assistant_message` [V] | same |
| Ended | `runs.exited` from `yard run` (exit code or signal); `SessionEnd` is extra | `runs.exited` only (no `SessionEnd` on a signal [V]) |

What cannot be known, and what replaces it:

| Not knowable | Replacement |
|---|---|
| Claude's trust dialog (no hook before it [V]) and any other dialog before the first hook (login, update notice) | The run is alive and no `SessionStart` arrived within 5 s: `waiting_on_me` with reason `terminal` and the text "Claude is asking something in the terminal". Cleared by the first hook event. Core types nothing. |
| Claude's sandbox network prompt (no `PermissionRequest` [D]) | `Notification`/`permission_prompt` after 6 s gives the same `terminal` reason. The policy's own `network_outside_allowlist` approval still comes first for every command the hook sees. |
| A Codex turn that dies of an API error (no `StopFailure`) [A] | The session stays "working"; the row shows the time of the last event, so a stuck agent is visible. No guessing. |
| Whether the owner has unsent text in the input box | Not replaced (section 4, "half-typed text"). |
| What is on the screen of an agent in another client | Not replaced. |

`waiting_on_me` + `terminal` is a new `WaitingReason`; `interrupted` is the second new one (section 6).

## 4. What replaces typing and reading

**One mechanism replaces every typed line: restart the CLI with its conversation and the text as the prompt argument** (`--resume <id> -- <text>`, `resume <id> -- <text>`, fact 1), done by `yard run` inside the same terminal. Measured: 2 s (Claude) and 5 s (Codex) from start to the finished short answer. **Approvals are answered by a hook that waits**, not by keys.

| Today | New | Reason |
|---|---|---|
| First prompt | Unchanged: prompt argument. | Already so. |
| Approval answered in the app, Claude: keys sent after matching the dialog on screen | `PreToolUse` answers `ask` as today, Claude shows its own dialog, and the new `yard hook permission` (the `PermissionRequest` hook) waits on Core's `hook.permission` for the owner's decision. Answered in the app: the hook returns allow or deny (with the note as `message`) and the dialog closes [V]. Answered in the terminal: as today, `PostToolUse` settles it as allowed, `Stop`/`UserPromptSubmit` as denied. | Both places keep working, and no dialog is parsed. The hook returns nothing 30 s before its timeout (timeout set to 3600 s), leaving the dialog to the terminal. |
| Approval, Codex: deny, then "retry the same call" typed | `yard hook check --agent codex` **waits** for the decision and then answers allow or deny; Codex shows "Running hook" meanwhile. `PermissionRequest` is held the same way for Codex's own escalation prompts [V]. If nobody answers within the limit: deny with "the owner has not answered; ask again later". | Removes the typed retry and the armed-retry bookkeeping. Held `PreToolUse` in Codex is [A]; fall back to deny + restart-with-prompt if it does not hold. |
| Approval of a network host, both: restart, wait for the input box, type "retry" | Restart with resume and the prompt "The approval was granted. Retry the same call now." (and that other calls that waited have to be made again) | No screen needed to know when to type. |
| Closing a `once` host after the turn: wait for an empty input box, restart, type the unsent text back | The host is closed at the next restart for any reason and, at the latest, when the owner sends the next prompt: the `UserPromptSubmit` hook blocks that prompt and Core restarts with resume and the same prompt. Until then the hook refuses calls to the host (as today). At the grant's expiry with the agent idle, Core restarts at once only if the session's terminal is not the one on screen. | The box cannot be read, so Core never restarts under the owner's hands. Cost: an idle agent's proxy keeps a spent host open longer; only background processes the agent left could use it. **(call, see open questions)** |
| Plan approved / changes requested: line typed (Claude), restart + line typed (Codex) | Both: set the gate, restart with resume and the line as prompt. | One path for both CLIs. |
| Plan text fallback: terminal tail | `last_assistant_message`, else the transcript named in the payload. No tail. | Fact 10. |
| Trust dialog, Claude: answered by Core after matching the screen | The owner answers it in the terminal, as in their own terminal; Core shows "asking in the terminal" (section 3). To see it once and not per agent, the owner trusts the worktree root and the scratch root once: subfolders inherit [V]. Codex: unchanged (`trust_level` in the generated profile). | Core must not press keys in a dialog it cannot see. Project consent stays Switchyard's own gate before any launch. |
| Half-typed text kept over a restart | Not kept. Core restarts only when the owner clicked something (approve plan, approve host, Continue, Bring it here) or sent a prompt. | Section 9. |
| Saved scrollback (`scrollback.txt`) | Removed. While the app runs the widget keeps its own scrollback, also across a restart inside it. After the app restarts, the resumed CLI prints its conversation again. For an ended agent Core keeps the last message of every turn (`Session.last_message`). | The CLI is the source of its own history. |
| `yard attach` from the owner's terminal: second view of the same tmux session | `yard run --take-over`: the agent moves to that terminal (stop there, resume here). | One pty, one owner. |
| Pane pids for the Machine screen | The pid reported by `runs.started`. | |
| "Is it gone?" (`tmux_status`) | `runs.exited`, or the run's connection closed and its pid (with start time) no longer exists. | |

## 5. Closing

**Decision: `yard run` stops its own agent with this sequence; Core only asks for it and records why.**

1. SIGTERM to the CLI process (after a closed terminal the kernel has already sent SIGHUP; both are handled the same [V]).
2. Wait up to 5 s (measured: under 1 s).
3. SIGTERM to everything the CLI left behind, wait 2 s, SIGKILL the rest.
4. If the CLI itself is still there after step 2: SIGKILL it, then step 3. The conversation is written as it goes, so it survives [V for Claude; Codex in the middle of a command untested].

Worst case 8 s per agent, all agents in parallel.

**What "everything the CLI left behind" means** (fact 3: Codex leaves its command running; Claude does after SIGKILL):

- Linux, local and remote: `yard run` makes itself a child subreaper before it starts the CLI, so every orphaned descendant becomes its child and can be found and killed. Reason: no dependency on systemd or cgroup rights, and it also works inside an ssh session. The CLI is started with a parent-death signal, so it ends even if `yard run` is killed.
- macOS: there is no subreaper. `yard run` records the CLI's descendants (pid, start time, process group) every 2 s and once more at stop, and signals those and their groups. A process that detached on purpose between two looks escapes. The marker sweep after a crash does not find everything either: macOS does not show the environment of Apple's own programs (`/bin/sh`, `/bin/zsh`, `sleep`), so a leftover that is one of them, and that no surviving `yard run` recorded, stays. This belongs in `known_gaps`.
- Both, as the net: every agent process carries `SWITCHYARD_SESSION_ID`. Core (locally) and the Runner (on a host) sweep for processes of the user with that variable that belong to no live run: when a run ends, at start, and on reconnect. Best effort: a command that cleared its environment is not found. This is stated in `known_gaps`.

| Event | What happens |
|---|---|
| Quit, no agent working | Client calls `runs.stop_all {reason: app_quit}`, Core tells every run to stop, answers when all ended or after 10 s; the client exits. |
| Quit while agents work | Dialog first: "3 agents are working. Quitting stops them now. They come back with their conversation when Switchyard opens, and wait for you to press Continue." Buttons: Quit, Cancel. The list names the agents. |
| Window closed | Nothing stops (the app keeps running). KDE without a tray: treated as Quit. |
| Update of Core | Agents are untouched (section 2.2). The launchd `AbandonProcessGroup` and systemd `KillMode=process` settings that existed for tmux are removed. |
| Update of the app, or of both | The same as Quit, with the dialog saying "Updating stops them now…"; after the restart they come back (section 6). `updates.install` refuses with -32005 while runs are live unless `stop_agents: true`. The old app stops every agent and closes its terminals first, and only then starts the new one and quits. macOS: from the moment the app knows that it is replaced it registers no more, so Core offers the agents to the new one only; and whatever hangs, it is gone 20 s after its quit was agreed. |
| Logout, shutdown | The system signals everything. `yard run` handles SIGTERM with the same sequence; macOS: the app answers "terminate later" and waits at most 8 s for the agents and 2 s for the terminals. Whatever is killed hard is found again at start as "interrupted". |
| The app crashes | The ptys close, every `yard run` gets SIGHUP and stops its agent, reports `terminal_closed`. Core keeps running and records it. |
| Core crashes | Agents keep running, hooks deny. Core comes back (launchd/systemd), runs re-adopt. |
| Both crash, power loss | Next start: sessions in a live state with no run after the 5 s adoption window are marked interrupted with cause `unknown`; the sweep removes leftovers. |
| Sleep | Local agents freeze and continue with the computer. A model request cut by the sleep ends the turn (`StopFailure` for Claude, shown as idle with the error and Continue). Remote: section 7. macOS: the app turns off sudden and automatic termination while runs are live. |

## 6. Coming back

Core records for every ended run: `Interruption {cause: app_quit|terminal_closed|connection|core_lost|update|unknown, was_working, at}`. `was_working` is true when the last turn event was not `Stop`, `Interrupt` or `StopFailure`.

A session becomes `done` only when the agent ended by itself (the CLI exited with code 0 while its terminal was there, for example after `/exit`) or the owner finished it. Every other end leaves it open, and **every open agent comes back by itself**, an idle one too. Only an agent that was cut off in its work asks for Continue.

| The agent was | State after the end | Comes back by itself | Then | Continue |
|---|---|---|---|---|
| idle at its prompt | `waiting_on_me` / `question` | yes, same conversation | the same | no |
| working | `waiting_on_me` / `interrupted` | yes, same conversation, waits | the same until Continue or a message | yes |
| waiting for an answer (its own question, an approval) | `waiting_on_me` / `interrupted`; the approval is closed as denied | yes, same conversation, waits | the same until Continue or a message | yes |
| waiting with a plan | `waiting_on_me` / `plan_ready` | yes, same conversation | the same; the plan can be approved | no |
| never used since its start | as before | yes, as a fresh start: the CLI has written no conversation yet, so none is lost | `waiting_on_me` / `question` | no |

The table is the same for every cause: the app quit (`app_quit`), the terminal or the app went away (`terminal_closed`), an update (`update`), a crash of everything or a reboot (`unknown`), and for a remote agent also a lost connection (`connection`). `interruption.cause` tells them apart until the next run starts. A crash of Core alone interrupts nothing: `yard run` finds the new Core, and state and terminal stay as they were.

- **When by itself.** When a host client registers, Core offers a resume for every session in `planning`, `running` or `waiting_on_me` that has no run, in this order: the session the client says is on screen, then sessions that were working, then by last activity. Sessions with no activity for 3 days are left asleep: Core does not offer them, also not when a client reports one as on screen. Selecting such an agent shows "Not used for 3 days." with **Start**, the same in all three apps: `terminal` is `none`, the state is one of the three above, it is not `interrupted`, and the later of `last_event_at` and `created_at` is more than 3 days ago. Start opens a terminal with the `sessions.attach_command` argv at once; its claim is the owner's request, and Core builds the resume for it. Continue works as for every interrupted agent. **(owner)**
- **Not all at once.** Two starts at a time, the next when a run reports `SessionStart` or 10 s passed. Reason: every CLI is a process of a few hundred MB, and a remote host limits simultaneous ssh logins. The existing limit of three resumes in five minutes per session stays.
- **A conversation that cannot be found.** Unchanged rule: never start over silently. Claude: the transcript is looked for first (as today). Codex: the same check is added in the session's private `CODEX_HOME` (today Codex is assumed to have one). A CLI that exits within 10 s of a resume counts as "could not be resumed": `failed` with the reason and the offer to start over with the original prompt.
- **A turn that was cut off.** The agent is resumed with **no** prompt and waits: `waiting_on_me` + `interrupted`, banner "Stopped in the middle of its work" with **Continue**. Continue is `sessions.continue {id}`: restart with resume and the prompt "You were interrupted. Check what is already done, then continue." Reason for not continuing by itself: a command may have run halfway, and the owner decides (unchanged call from design.md). An idle agent comes back idle with no banner. Approvals that were pending are closed as denied, as today.
- **Cost of a resume.** Starting: 2 to 5 s and no input from the owner. A resume without a prompt is expected to make no model request [A]; the first message after it sends the whole conversation again at the uncached price if the provider's cache has expired (minutes), which is the same as for an agent that sat idle in tmux that long. Each restart-with-prompt (section 4) costs one such start.

## 7. Remote hosts

**Decision: the same `yard run`, on both ends. Locally it starts `ssh -tt` to the host; on the host the Runner binary, called as `yard run --host`, claims the launch from the Runner and is the CLI's parent on the pty that sshd made.** Reason: the terminal talks to the CLI through ssh only, sizes and keys travel natively, and launch, clean-up and reporting are the code that already runs locally.

- **Launch.** Core sends the launch (argv, environment, cwd) to the Runner over the existing link as `offer_launch {session_id, launch, generation}`, valid 30 s, held in memory only. The local `yard run` gets `{kind: ssh, argv}`: `ssh -tt -o BatchMode=yes -o StrictHostKeyChecking=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ClearAllForwardings=yes -o ForwardAgent=no -o ForwardX11=no -o ControlPath=none -- <target> .local/bin/yard run --host <session-id>`. No secret and no ticket is in that argv. The host side claims on a new Runner socket `run.sock` (0600, peer uid checked, hidden from the agent's sandbox like `control.sock`).
- **What the Runner still does.** Worktrees, scratch folders, files, rules, project scan, per-session agent sockets relaying hooks and credentials, and new: holding launch offers, relaying `runs.started`/`runs.exited` to Core (two more methods allowed on the link, scoped to the host as today), the leftover sweep, and the parity operations of the table below. It no longer runs tmux, captures, or types.
- **Size changes.** ssh forwards them; nothing to build.
- **Multiplexing.** None in v1: one ssh connection per agent terminal, plus the link. Reason: a shared master makes every agent depend on one connection and puts a control socket on the laptop; the price is one handshake per start, bounded by "two at a time". `ControlPath=none` makes this independent of the owner's ssh config.
- **Connection drops.** Locally ssh ends with 255 within 45 s; `yard run` stays, writes one line in the terminal ("Connection to <host> lost. Reconnecting."), reports `cause: connection`, and claims again when Core says the host is connected. On the host: the pty closes when sshd notices; because that can take long, the Runner tells every `yard run --host` to stop when the Core link has been down for 60 s (an agent without Core cannot pass a hook anyway), and before any new launch for a session it stops what is left of the old one. After reconnect: resume by itself, with the same "cut off waits for Continue" rule.
- **An end that the agent did not choose.** `yard run --host` ends with 255, as ssh does for a lost connection, whenever its CLI did not end by itself: the Runner stopped it, Core refused it, or its launch could not be claimed now. The `yard run` here then claims again, so the agent comes back in the same terminal. A CLI that ended by itself keeps its exit code; its own 255 is passed on as 1, and Core hears the real code from the Runner.
- **The Runner restarts.** Its agents go on. `yard run --host` finds the new Runner, which holds the run and opens the agent's socket again (hooks deny until then). Which processes are a `yard run --host` it reads from `yards.json` in its folder, so that what an agent starts cannot claim a launch in the meantime either. When Core is back it is asked about every such run, and what it refuses is stopped. If Core stays away for 60 s they are stopped as above.
- **Orphans on the host.** Subreaper plus the Runner's sweep (section 5).
- **Credentials.** Unchanged: nothing stored on the host, helpers call the per-session agent socket, the Runner relays to Core. No agent forwarding. The CLIs' own logins must exist on the host; `hosts.check` reports for each CLI: found, version, logged in.
- **Typing speed.** Keys go over the network; the app cannot make a far host feel local.

### Parity: what differs today between local and remote

| Feature | Today on a remote host | Needed for parity |
|---|---|---|
| Agent survives a disconnect or a sleeping laptop | Yes (tmux) | No longer; resume by itself (above). Owner's decision. |
| Attach while the link is down | Works (plain ssh + tmux) | Needs the link (the launch comes through it). |
| Finding the agent programs, choosing which one (`agents.programs`) | This computer only | Runner op `programs` (the Runner already has the search) + `host` param; a chosen path per host. |
| CLI login state | `hosts.check`; Codex by the exit code of `codex login status` (0 yes, 1 no, else unknown) | Done. |
| Machine screen (load per session) | Local sessions only | Runner op `sample {pids}`; `machine.status` takes `host`. |
| Suggested repository for a new agent (workspaces.md) | This computer only | Runner op `repo_candidates` with the same limits; `host` param on the suggestion call. |
| Extra folders (`extra_folders`, `open_folder`) | As on this computer: the Runner resolves and checks them | Done (`check_folder`, `folder_to_offer`, `agents_in`, `usable_folders`). |
| Links inside `~/.claude`/`~/.codex` protected | Yes, resolved on the host | Done (`sandbox_files`). |
| Git layout pinned at start; diff against it | Recorded, judged and given back by the Runner | Done (`record_git`, `session_git`, `diff`, `release_git`). |
| Graduate a scratch agent | Refused | Allowed once the layout record exists on the host. |
| Draft pull request at finish | Skipped | Core opens it with the remote URL from the host's record. |
| Plan text from the transcript file | Payload text only | Runner op `read_transcript`, limited to the CLI's own folders. |
| Usage history | The Runner sends totals per day | Done (`usage`). |
| Global files, skills and plugins of the host | This computer's files | See the next section. |
| Sandbox | Counts as Linux; hosts must be Linux with the packages of sandbox.md | Unchanged. A macOS host is not supported; say so in `hosts.add`. |
| tmux required on the host | Yes | Removed from `yard host add`. |

### Not yet for agents on a remote computer, planned for 0.1.3

The apps say so where the function is; nothing fails without a word. In every case the rule stays: the Runner looks and acts on the host, Core decides, and an older Runner is reported as needing an update.

| Missing | Place in the code | Approach |
|---|---|---|
| Opening folders outside the workspace | Switched off in one function, `may_open_folders` in `crates/core/src/engine/folders.rs`. Until then a write outside the workspace is refused there, and nothing can be opened. | The parts behind it are written: the Runner resolves and checks the folders. Turn the function on, run the ignored tests in `crates/core/tests/folders_remote.rs` and `direct_remote.rs`, and settle Claude's own question (the Runner must look again when it is asked). |
| Machine load of an agent | `crates/core/src/engine/machine/` (`sampler.rs`, `linux.rs`, `procfs.rs`) reads this computer's processes | Move the Linux probe to the Runner behind a `runner.exec` op `sample {sessions}`; Core keeps the history per host and `machine.status` takes `host`. Asked only while the Machine page is open. |
| Suggested repository for a new agent | `crates/core/src/engine/suggest.rs`: `discover` walks this computer's folders, `workspace_suggest` | An op `repo_candidates {seeds}` with the same limits runs `discover` on the host; the question to Claude Code or Codex stays on this computer. `workspace.suggest` takes `host`, and the apps ask again when the host changes. |
| Skills, plugins and global files of the host | `crates/core/src/engine/ext.rs`, `crates/core/src/engine/tool_files/` | Both work on a home folder: run them in the Runner behind ops with the same checks, `host` on `extensions.*` and `tool_files.*`, a host picker on the two pages, the admin unlock for writing as today. |
| Path of `claude` and `codex` for each host | Settings `claude_path`, `codex_path`; `crates/core/src/engine/programs.rs`, `crates/runner/src/check.rs` | A path for each host in `Host`, checked by the Runner when it is saved and passed with the launch. Until then the Runner finds the programs by itself. |
| Draft pull request at finish | `sessions_finish` in `crates/core/src/engine/sessions.rs` skips it with a warning; `draft_pr_in_repo` in `crates/intake/src/finish.rs` needs the repository here | Core opens it from here with the origin, branch and base that were recorded on the host; the push goes through the host's git with the credential helper. No token goes to the host. |
| Graduate a scratch agent | `sessions_graduate` in `crates/core/src/engine/sessions.rs` refuses | An op `graduate {from, to}` that moves the folder on the host and never over an existing one; the agent restarts in the new folder. |

## 8. Migration

- **Agents still in tmux when the update arrives.** An old agent and its resumed copy must never use one conversation, so the old ones are ended before anything is offered. Core connects to the socket of its data folder's own old server (`<data>/tmux/server.sock`) and asks the system for the process at the other end, so that nothing is taken for ours because of its name. The agents below it get SIGTERM, which keeps the conversation [V], and 5 s; then the rest and the server. The sessions become interrupted with cause `update` and are offered like after a crash. When the server cannot be asked or something does not end, or a process with the session's old socket is still there although it left the server, the session is not offered: it shows the reason, and only Continue starts it. The Runner does the same on a host. No tmux program is needed for this. `Session.tmux_target` stays in the type, empty and ignored, for one release.
- **Packages.** macOS: `build-tmux.sh`, the tmux helper, its licences and the signing entry go; the launchd key that kept tmux alive goes. Linux: `tmux` leaves `Depends`, `KillMode=process` leaves the unit, `test-deb.sh` and `test-update.*` stop using tmux. Homebrew description changes. sandbox.md keeps the tmux socket folders: they are the owner's own.
- **Older client, new Core.** `sessions.attach_command` keeps its name and shape and returns `[yard, run, <id>]`, so an old client's terminal just works; it lacks hidden terminals and the quit dialog, and its agents stop when its terminals close. **New client, older Core:** `system.ping` has no `direct_terminal` capability: the client behaves as today.
- **Older Runner.** `runner.hello` protocol becomes 2. A host on protocol 1 shows "needs update"; Core installs the matching Runner the way `yard host add` does, then the new Runner sweeps the old tmux agents. **(call: by itself or on a click, see open questions)**

## 9. What the owner loses or sees differently

- Agents work only while Switchyard is open. Closing the window is fine; quitting stops them, and they come back when it opens.
- A remote agent stops about a minute after the connection drops or the laptop sleeps, and comes back by itself; work in the middle of a step waits for Continue.
- One agent is visible in one place. `yard attach` moves it to your terminal instead of mirroring it.
- A new agent needs the app (or `yard attach`) to start. Created from the command line with the app closed, it waits.
- Text you typed into the agent's box and did not send is lost when you click something that restarts the agent (approve a plan, approve a network host, Continue).
- Approving a plan or a network host shows the CLI closing and starting again in the terminal (a few seconds), instead of a typed line.
- With Codex, an approval asked by Switchyard's policy is answered in the app; the terminal shows "Running hook" while it waits. With Claude both places work.
- Claude's "Trust this folder?" is answered by you, once for the folder that holds the worktrees.
- An ended agent no longer has its saved screen text; its conversation and last message are kept.
- What you gain: the terminal is the CLI itself with no layer in between, a Core update no longer touches agents, no tmux to install or bundle, and state no longer depends on how a dialog is drawn.

## 10. Tasks for builders

Order: T1 first (contract). Then T2, T3, T4, T5 in parallel. T6 after T2+T3. T7, T8, T9 (clients) in parallel after T1 against a fake Core, final check after T3. T10 after T6. T11 last. Every task: test first, see it fail for the stated reason, then build.

**T1 Contract (proto, api.md).** Files: `crates/proto/src/model.rs`, `rpc.rs`, `docs/api.md`.
- Types: `Launch {run_id: String, generation: u64, kind: LaunchKind, argv: Vec<String>, env: BTreeMap<String,String>, cwd: String, stop: StopPlan}`, `LaunchKind {Local, Ssh}`, `StopPlan {term_wait_ms, kill_wait_ms}`, `RunExit {exit_code: Option<i32>, signal: Option<i32>, cause: ExitCause}`, `ExitCause {Exited, TerminalClosed, Stopped, Restart, Connection}`, `Interruption {cause, was_working, at}`, `TerminalStatus {None, Wanted, Live, Elsewhere}`.
- `Session` gains `terminal`, `interruption`, `last_message`, `last_event_at` (all omitted when empty); `WaitingReason` gains `Terminal`, `Interrupted`.
- Methods: `runs.claim`, `runs.started`, `runs.exited`, `runs.adopt`, `runs.stop_all`, `terminals.register`, `sessions.continue`, `hook.permission`, `hosts.check`; events `terminal_wanted`, run-side requests `restart`, `stop`. `system.ping` gains `capabilities: ["direct_terminal"]`.
- Tests: `launch_round_trips_and_debug_hides_env` (the `Debug` of `Launch` prints variable names only), `old_session_json_without_new_fields_parses`.
- Done when: api.md describes every method with errors, and the Swift and Qt mirrors compile against fixtures.

**T2 `yard run` (crates/yard, new `run.rs`, `proc.rs`).**
- `pub fn run(ctx: &Ctx, session: &str, take_over: bool, host_side: bool) -> Result<ExitCode, Failure>`; `fn spawn_on_tty(launch: &Launch, terminal_env: &[(String,String)]) -> io::Result<Child>`; `fn stop_tree(child: &mut Child, plan: &StopPlan, tracker: &mut Tracker) -> RunExit`; `trait Tracker { fn refresh(&mut self); fn survivors(&self) -> Vec<Pid>; }` with a subreaper implementation (Linux) and a snapshot one (macOS).
- Tests (real ptys, a fake CLI script, a fake Core socket): `child_gets_only_core_env_plus_terminal_vars`; `child_is_foreground_group_and_sees_resize`; `closing_the_pty_stops_child_and_reports_terminal_closed`; `orphan_left_by_child_is_killed` (child starts `setsid sleep`, both platforms); `child_that_ignores_term_is_killed_after_the_limit`; `restart_runs_the_next_launch_in_the_same_pty_and_restores_modes`; `core_going_away_keeps_child_and_adopts_again`; `nothing_secret_in_argv_or_stderr`; `ssh_kind_255_waits_for_host_and_claims_again`.
- Done when: all pass on macOS and Linux, and `yard attach` is an alias with `--take-over`.

**T3 Core runs (crates/core/src/engine, new `runs.rs`; `sessions.rs`, `mod.rs`, `dispatch.rs`).**
- `launch_agent` ends in `offer_launch(&Session, Launch)` instead of `tmux_new`. `fn claim(&self, peer: Peer, p: ClaimParams) -> ApiResult`, `fn adopt(..)`, `fn run_exited(..)`, `async fn restart_run(&self, id: &str, prompt: Option<String>) -> bool` (replaces `restart_with_resume` + `type_into_agent`), `async fn stop_run(&self, id: &str, cause) -> Result<(), RpcError>` (replaces `stop_agent`), `fn peer_is_agent(&self, pid: u32) -> bool`.
- `recover()`: adoption window, then interruptions; no tmux.
- Tests: `claim_returns_what_launch_agent_built_and_only_once`; `second_claim_conflicts_and_take_over_stops_the_first`; `claim_from_a_process_under_an_agent_is_refused`; `claim_is_not_served_on_agent_or_link_sockets`; `claim_result_never_reaches_the_log`; `session_needing_consent_gets_no_offer`; `core_restart_adopts_a_live_run_and_keeps_state`; `no_adoption_marks_interrupted_with_was_working`; `plan_approval_restarts_with_prompt_and_opens_the_gate_first`; `quick_exit_after_resume_fails_with_start_over_offer`; `codex_conversation_missing_is_not_resumed_blindly`.
- Done when: the existing resume and reboot tests pass with a fake `yard run` in place of the fake tmux, and no engine file imports `tmux`.

**T4 State from hooks (crates/core/src/engine/hooks.rs, monitor.rs; crates/policies/src/agents.rs; crates/yard/src/hook.rs).**
- Generated settings register the events of section 3; `yard hook permission` added; `yard hook check --agent codex` waits. `async fn hook_permission(&self, p: HookPermission) -> ApiResult` waits for the matching pending approval's decision. `fn apply_event(&self, s: &Session, e: &HookEvent)` is the whole state table; `monitor_loop` only watches "no SessionStart after 5 s" and run liveness.
- Tests: one per row of the state table (`stop_makes_idle`, `interrupt_makes_idle`, `stop_failure_shows_error`, `ask_user_question_is_question`, `permission_request_without_policy_approval_is_terminal_reason`, `no_session_start_in_time_is_terminal_reason_and_first_event_clears_it`); `permission_hook_returns_app_decision`; `permission_hook_gives_up_before_timeout_without_deciding`; `terminal_answer_settles_as_today`; `codex_check_waits_then_allows_or_denies_with_note`; `core_unreachable_denies`.
- Done when: `state.rs` screen functions and their tests are deleted and nothing calls them; one live check per CLI is recorded in the PR (held Codex `PreToolUse`, Claude dialog answered on screen while the hook waits).

**T5 Leftover sweep (crates/proto/src/process.rs or the machine module's process listing, shared with the Runner).**
- `fn processes_of_session(id: &str) -> Vec<ProcInfo>` (environment marker; `/proc/<pid>/environ`, `KERN_PROCARGS2`), `fn sweep(live: &HashSet<RunKey>) -> Vec<Killed>`.
- Tests: `finds_a_detached_process_by_marker`, `leaves_processes_of_live_runs_alone`, `pid_reuse_is_not_killed` (start time differs), `other_users_and_unmarked_processes_are_untouched`.

**T6 Hosts and approvals that restart (nethosts.rs, approvals.rs).** Replace box reading: `close_spent_hosts` by the rule of section 4; network approval and Codex profile changes use `restart_run(id, Some(prompt))`. Tests: `once_host_closes_at_next_prompt_and_the_prompt_is_resent`, `expired_grant_restarts_only_when_not_on_screen`, `approval_restart_carries_the_retry_prompt`, `nothing_is_typed_anywhere` (the workspace has no send operation left).

**T7 macOS, T8 GNOME, T9 KDE (apps/*).** Same behaviour in each: register as terminal host; create a terminal on `terminal_wanted`, hidden or shown; run the argv of `sessions.attach_command`; states `wanted` ("Starts when…"), `elsewhere` ("Bring it here"), asleep; `interrupted` banner with Continue; quit dialog and `runs.stop_all`; update dialog wording; the `terminal` waiting reason. View-model tests in each app: `terminal_wanted_creates_one_terminal_per_session`, `quit_with_working_agents_asks_and_names_them`, `quit_waits_for_stop_all_at_most_10s`, `elsewhere_offers_take_over`, `interrupted_shows_continue_and_calls_it`, `old_core_without_capability_keeps_old_wording`. macOS additionally: a hidden libghostty surface keeps running its program (spike first; if not, keep surfaces in an off-screen window). KDE: without a tray, closing the window follows the quit path.

**T10 Runner (crates/runner).** Remove tmux ops; add `offer_launch`, `run.sock`, relays, the 60 s link-loss stop, stop-before-new-launch, sweep at start and reconnect, `hosts.check`, protocol 2. Tests in `tests/link.rs` with the fake ssh: `host_side_claims_once_within_30s`, `link_down_60s_stops_runs`, `new_launch_stops_the_old_run_first`, `agent_cannot_reach_run_sock`, `protocol_1_runner_is_reported_as_needing_update`, `started_and_exited_are_scoped_to_their_host`. The parity operations of section 7 are separate follow-up tasks, one per row.

**T11 Removal and packaging.** Delete `crates/workspace/src/tmux.rs`, the bundled tmux, the unit and plist settings; migration sweep at first start; docs (design.md 4.2, api.md, remote.md, sandbox.md). Tests: `first_start_after_update_ends_tmux_agents_and_marks_update`; package tests of section 8. Done when `grep -ri tmux` finds only the migration code and the release notes.

## 11. Answered questions (2026-12-22)

By the owner:

1. Claude's trust question: answered once for the folder that holds the worktrees (and the scratch root). Switchyard keeps showing a repository's own hooks and risky settings before the agent starts.
2. Remote hosts: Linux only. A Mac as a remote host is not needed.

Chosen, told to the owner:

3. At start every open agent resumes, two at a time, the one on screen first; agents not used for 3 days wait for a click on Start.
4. Quitting while agents work: Quit or Cancel.
5. A `once` network host closes at the next restart, at the latest with the next prompt (section 4); the hook refuses calls to it in between.
6. An old Runner on a host is updated on a click, because it stops the agents there.
