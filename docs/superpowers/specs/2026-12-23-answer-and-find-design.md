# Answer, find and group agents faster

Chosen by the owner on 2026-12-23 for 0.1.9 from the page "Switchyard: 20 ideas": numbers 1, 2, 5 and 6, as drawn there. For Mac, GNOME and KDE.

**Why.** Four agents ask something and four terminals must be opened; a small question pulls the owner back into the app; the search only filters the sidebar; with 15 agents, work of different projects is mixed in one list.

## 1. Questions: all in one place

- An entry "Questions" with a count in the sidebar, above the Inbox, shown while something is open. It lists every open question of every agent, oldest first; the first is open with the content of today's dropdown, the others are one line each: agent, project, how long ago, what it asks.
- Keys: Y yes, N no, a digit for a choice, T or Tab into the text field, Down or S to skip (goes to the end, nothing is sent), Return opens a line. In a text field the letters are text. After an answer the next question opens; its keys work only after it was drawn, so a key held down never answers the next one.
- Finished turns are a second, closed group "Finished, your turn" below, in teal, with the field for the next message. They are not in the count.
- An agent that only its own terminal can answer (a typed answer or Codex with the terminal elsewhere, -32010, `waiting_reason: terminal`) has "Open agent" in place of the buttons.
- The answer path, its errors and the Codex rules are those of the dropdown (`2026-12-23-answer-questions-design.md`): one shared model, not a copy. An app types into any agent whose terminal it runs, shown or not.
- Nothing open: "Nobody asks you anything."

## 2. Answer from the notification

- `waiting_on_you` notices carry `question_id`. The app finds the question in the session and offers: yes and no for a permission or plan; the options when there is one single-choice question with at most three (else the first two and "Open"); "Reply..." where the system has a text field (macOS). A finished turn: "Reply...".
- The text shows the command or question whole as far as the system allows. A click on the notification opens the agent with its dropdown.
- An answer goes only to the question that the notification showed. When that one is not open any more nothing is sent; the notification is replaced by "That question is already answered."; a failure says so and opens the agent on a click.
- A notification with a question stays until the question ends, then the app withdraws it. All others go after about five seconds, as today.
- GNOME and KDE: at most three buttons, no text field unless the desktop offers one (KDE `x-kde-reply` when the server reports it).
- An app that does not run the agent's terminal offers what Claude's waiting hook can take (yes, no, a choice); for typed answers and Codex only "Open".

## 5. Jump anywhere

- Cmd-K on the Mac, Ctrl-Shift-K on Linux (Ctrl-K belongs to the terminal), and a menu entry. A field in the middle of the window over everything; it works while the terminal has the keyboard, and Escape gives the keyboard back.
- Groups: Agents, Inbox, Do, Settings. Found by name, ticket key, project, branch, title. Every typed word must occur; order: start of a word before the middle, waiting agents first, then the latest. At most six per group. With an empty field: agents that ask, then the last used agents, then the usual actions.
- Do: New agent (with the typed text as its task), Answer Yes to NAME (only for a yes or no question; shows the command below it), Questions, Refresh Inbox, Finish NAME, Check for updates, and every settings page.
- Up, Down, Return, click. 500 entries are filtered without a visible delay.

## 6. Group by project, pin, colour

- "Group agents by": State (as today, the default), Project, Computer. Kept by each app, like its other view settings.
- Project is the name of `repo_path`'s last folder; without one "Scratch". Two different folders of the same name show their parent as well. Inside a project or computer: agents that ask first, then finished turns, running, the rest.
- Pin and Unpin in the menu of an agent. Pinned agents are a group of their own on top, in every grouping. Finished with "Finish" or removed: the pin goes with it.
- A project has a colour out of eight (none by default), chosen in the menu of its group and of its agents: a thin bar at the left of its agents, in every grouping and in the Questions list. The colours differ from orange, teal and red, which mean something.
- Pins and colours are stored in Core, so every app of the owner shows the same.

## Contract

| | |
|---|---|
| `Session.pinned: bool` | default false, left out when false |
| `sessions.pin {id, pinned}` -> `Session` | `session_changed` follows |
| `projects.list` -> `[{path, color}]`, `projects.set_color {path, color?}` -> the same list | `color`: `blue`, `purple`, `pink`, `yellow`, `green`, `brown`, `indigo`, `grey`; null removes it; another word is -32602. `path` is a `repo_path`; `""` is Scratch. Event `projects_changed` |
| Notice `waiting_on_you` | gets `question_id` when a question is open |

An old Core answers -32601: pin and colour are then not offered.

## Plan

1. Core: the contract above, `docs/api.md`, tests.
2. Mac: all four, pictures to the owner. 3. GNOME. 4. KDE.

**Review focus:** two apps answering the same question; a key held down; a question that ends while its text is typed; a notification of an agent that was removed; 50 agents; long names; an agent on another computer with the same folder path.

## Decided after the review

- **One count.** The app icon, tray or menu bar and the Questions page show the same number: every agent that waits for the owner, except finished turns. An agent without a question that Switchyard can show (interrupted, or an older Core) is on the page as a line with "Open agent" only.
- **A reply typed for a question that ended** is kept as a draft of that agent, not thrown away.
- **Question notifications of an earlier run** are withdrawn: when the app quits, and at start for those a crash left where the desktop allows it.
- **An Inbox item the app selects by itself** (on opening the Inbox, after dismissing) is read whole and counts as seen when it has stayed selected on a visible screen for 1.5 s; dismissing several quickly opens none of those in between.
