# Switchyard in the desktop's search

**Status.** Chosen by the owner on 2026-12-26 as one of the next integrations. A proposal; nothing is built, and nothing gets built before the owner approves it. Everything here is **our call** unless it says otherwise; the calls that matter are listed at the end.

## What the owner gets, and why

The owner types in KRunner, in GNOME's overview or in Spotlight and finds an agent by its name, ticket key, project or branch. Return opens Switchyard on that agent. "agent fix the login" opens the New agent form with that text filled in. A line says how many agents wait.

Today this needs the window first: the jump field lives inside it.

## Goals
- Find an agent and go to it from the desktop's own search, on all three desktops.
- Start a new agent from there, with the typed words as its task.
- See that agents wait, and go to them.
- Work while the app is closed, as far as that is honest (see "Which half runs").
- One switch for whether names of agents reach the desktop's search.

## Not goals

- Answering a question, finishing an agent or anything else that acts, from the search. The search opens; the app acts.
- Search in old conversations (`search.query`). That stays in the app.
- An extension in Raycast's store or an Alfred workflow. The address scheme below is the door for a small script later.
- A new global shortcut or a search window of our own.
- Starting Core from the search.

## Must not happen
- Pressing Return in the desktop's search starts an agent, answers a question or sends anything.
- The text of a question, a command, a brief or a ticket's body in the desktop's search.
- Typed words on a command line, where other users of the computer can read them.
- A name of an agent left in the Mac's search index after the owner switched this off.
- A slow desktop: no answer within 300 ms is no answer.

## How it works today
- **Jump field.** Each app matches its own list (`jump.cpp`, `jump.rs`, `SwitchyardKit`): every word must occur, waiting agents first, six a group.
- **One app at a time.** KDE's `SingleInstance` holds a D-Bus name; a second start calls `Show(token)`, "the only thing another process can ask", and ends. GNOME is a `GApplication`; its `--screen agent:ID` works only for a first start.
- **Notices** open an agent through `openAgent` (KDE), app actions like `open-agent` (GNOME) and the notifier (Mac).
- **Packages.** One desktop file for each Linux app; no search provider, runner or address scheme. The Mac app is built with `swift build` and a Makefile, not an Xcode project, and the release signs it ad hoc (`release.yml` sets no identity).
- **Core's socket.** Any program of the owner may call every method. Agents stop when the app quits and come back when it opens (design.md 4.2).

## Approaches

| | What it costs |
|---|---|
| **A. Each app answers the desktop itself.** | Three implementations. On Linux it works only while the app runs, or the desktop starts the whole app at the first typed letter, which brings the agents back. |
| **B. A small helper on Linux, the app on the Mac (recommended).** One new program, `switchyard-launcher`, speaks both Linux search protocols and asks Core. The Mac app keeps a Spotlight index and has an address scheme; App Intents follow after a trial. | One new crate and one new Core method. The Mac differs from Linux in what works while the app is closed. |
| **C. Address scheme only.** `switchyard://…` on all three, and the owner wires up KRunner web shortcuts, Raycast or Alfred. | Half a day. No search by name: the owner must know the id. Not what was asked for. |

**Recommendation: B.** A helper runs only while the owner searches and needs no change to how the apps start. On the Mac only the signed app may write its Spotlight index, so the work belongs in the app.

**App Intents on the Mac come in two steps.** Apple's tool that makes the metadata for App Intents runs as a step of Xcode's build; a plain `swift build` does not run it (Apple Developer Forums, threads 759160 and 766501, read 2026-12-26). Our app is built with `swift build`. So:

1. **Now:** a Spotlight index of the agents with plain Core Spotlight (`CSSearchableItem`), and the address scheme. No App Intents.
2. **After a trial of one day:** run the metadata tool by hand in the Makefile. If Spotlight then lists a test intent from the released, ad hoc signed package, add `OpenAgentIntent`, `NewAgentIntent` and App Shortcuts. If not, step 1 stays, and the owner hears why.

## Which half runs

| App | Core | Linux | Mac |
|---|---|---|---|
| open | runs | Everything. Return hands the place to the running window. | Everything. |
| closed | runs | Everything. Return starts the app on that place. The agents come back then, as at every start. | Agents are found from the index as it was when the app closed. "New agent" only after step 2. |
| open | stopped | Typing "yard" shows one line: "Switchyard Core is not running". Return shows the window. | The index still answers. The app says what it says today. |
| closed | stopped | The same one line. | The index still answers; Return opens the app. |

The helper never starts Core and never starts an agent.

## What the owner sees

**KRunner** (results appear from two letters on):

```
 Switchyard
 DO-4631 dev mongo to docdb                      asks · infra
 login-fix                                    running · webshop
 Questions                                        2 agents wait
```

**After the word "agent" or "yard":**

```
 agent fix the login
 New agent: fix the login                   opens the form
```

"yard" alone lists Questions, New agent and Open Switchyard.

- A line: the agent's name with its ticket key; at the right its state in one word and the project.
- At most six lines, agents that ask first, then the latest. GNOME shows three for each app.
- "New agent: TEXT" appears only after "agent" or "yard", so that not every search of the owner offers one.
- Return on an agent opens it; one that asks opens at its question, as a notification does.
- Return on "New agent: TEXT" opens the New agent form with the text as first prompt. Nothing starts before the owner presses Start there.
- GNOME and Spotlight show the same two parts, the second below the name.

**Settings, General, a section "Desktop search"** (the same in all three apps):

```
 Desktop search
 Find agents from the desktop's search                 [on]
   Their names, ticket keys, projects and branches show
   as you type.
 Also Inbox items                                      [off]
   Titles of tickets and messages from other people.
 Switch the whole search off in: System Settings, Search
```

- The last line names the desktop's own place: KDE "System Settings, Search, Plasma Search"; GNOME "Settings, Search"; Mac "System Settings, Spotlight".
- On the Mac the first switch has one more line: "The names are stored in this Mac's search index. Apple says Apple Intelligence and Siri can use what is in it."
- With the first switch off, the search offers only "New agent", "Questions" (with no count) and "Open Switchyard".

## Data, calls and storage

**Core (all additive).**

- `launcher.query {words, limit?}` answers `{entries: [{kind, id?, title, note, waiting}]}`. `kind` is `agent`, `item`, `new`, `questions` or `open`. One matcher in Rust with the rules of the jump field; it applies the two switches. `limit` is 6 unless given, at most 20.
- `Settings.launcher`: `{agents: bool, inbox: bool}`.
- Capability `launcher`.
- An entry never carries a question's text, a command, a body or a path. `title` is at most 120 characters, without control characters.

**The helper** (`crates/launcher`, binary `switchyard-launcher`, in both Linux packages).

- Owns the name `com.rcsslabs.switchyard.Launcher`. Started by D-Bus through a service file; ends after 60 seconds without a call.
- `/krunner` speaks `org.kde.krunner1`: `Match`, `Run`, `Actions` (none), `SetActivationToken`, `Teardown`.
- `/search` speaks `org.gnome.Shell.SearchProvider2`: `GetInitialResultSet`, `GetSubsearchResultSet`, `GetResultMetas`, `ActivateResult`, `LaunchSearch`.
- Each call is one `launcher.query` on Core's socket, held open while the helper lives, with 300 ms to answer.
- Return starts `switchyard` with the place in the environment (`SWITCHYARD_OPEN`: `agent:ID`, `ask:ID`, `new`, `questions`, `item:ID`; `SWITCHYARD_OPEN_TEXT`) and KRunner's activation token.
- It stores nothing and writes no typed words to a log.
- D-Bus through `zbus` (MIT; the GNOME app already ships 5.19.0 through its tray).

**The Linux apps** read `SWITCHYARD_OPEN` at start. A second start hands the place to the running app and ends: KDE through a new method `Open(place, text, token)` beside `Show`, GNOME through one new app action. A place of an unknown kind only shows the window.

**Files in the packages.**

- KDE: `/usr/share/krunner/dbusplugins/com.rcsslabs.switchyard.desktop` (`X-Plasma-API=DBus`, service, path, `X-Plasma-Runner-Min-Letter-Count=2`).
- GNOME: `/usr/share/gnome-shell/search-providers/com.rcsslabs.switchyard.search-provider.ini` (`DesktopId`, `BusName`, `ObjectPath`, `Version=2`).
- Both: `/usr/share/dbus-1/services/com.rcsslabs.switchyard.Launcher.service`.
- The desktop file gains `MimeType=x-scheme-handler/switchyard`.

**The Mac app.**

- A Spotlight index with a name of its own. One item for each agent that is not removed: name with key as title; state and project as description. Inbox items only with the second switch.
- Kept in step with `session_changed` and `session_removed`, and compared whole at every start.
- Switching off deletes every item and waits for the Mac to confirm before the switch shows off.
- `uninstall.sh` runs the app once with `--clear-search-index` before it removes it.
- The address scheme `switchyard://agent/ID`, `switchyard://new?text=…`, `switchyard://questions`, on Linux too. It takes the same places and nothing else.

**An older Core** does not know `launcher.query`. The helper then offers only "Open Switchyard" after "yard". The Mac app needs no new method.

## Safety

- **No new barrier, and none claimed.** Whatever the helper tells, Core's socket already tells any program of the owner.
- **One new opening, said plainly.** The helper answers on the session bus. A sandboxed program (Flatpak, Snap) that may talk to that name could read names of agents, though it cannot reach Core's socket. It can read no more than names, and can make the app open a place, not act.
- **The helper has no method that acts.** It cannot start, answer, finish or change a setting. The address scheme cannot either: a web page may open `switchyard://new?text=…`, and all it gets is a form the owner must still send. The text is shown as text, cut at 2,000 characters.
- **Typed words** travel over D-Bus and in the environment of the started app, never on a command line.
- **What the desktop keeps.** KRunner and GNOME ask live. Spotlight keeps an index on disk; the Mac's extra line says so.
- Names of credentials, servers and profiles are not searched.

## Failures

| What happens | What the owner sees |
|---|---|
| Core does not answer in 300 ms | No results from Switchyard for that keystroke. |
| Core is stopped | After "yard": "Switchyard Core is not running". |
| The agent was removed since the search | The app opens and says: "That agent is not there any more." On the Mac its entry is deleted. |
| The index cannot be cleared | The switch stays on: "Could not clear the search index. Try again." |

## Tests
- **Core:** the matcher with recorded sessions: words, order, six, both switches, no field of a question in any entry.
- **Helper**, on a private session bus (`dbus-run-session`) with a real Core in a temporary folder, never the owner's: both interfaces answer in their types; Return starts a stand-in `switchyard` with the right environment and an empty command line; no Core, a slow one, an older one; the idle end.
- **Linux apps:** each kind of place, a bad one, a removed agent; the two switches.
- **Mac:** the items that sessions and switches give; addresses, also bad ones; off deletes all. Spotlight itself is not automated.
- **Packages:** `test-deb.sh` finds the three files and validates them.
- **Done when** those pass and the owner has, on each desktop, found an agent with the app open and closed, opened the New agent form from the search, and switched names off and seen them gone.

## Size

Eight tasks. T1 first; then T2 to T6 side by side; T7 after T6; T8 last.

| Task | Files it shares with other work |
|---|---|
| T1 Core: `launcher.query`, settings, capability | `crates/proto`, `crates/core` (settings, method table), `docs/api.md` |
| T2 The helper | new crate; `Cargo.toml`, `Cargo.lock` |
| T3 KDE: `Open`, the section in Settings | `singleinstance.*`, `main.cpp`, `mainwindow.cpp`, the General pane |
| T4 GNOME: the action, the section in Settings | `main.rs`, `settings.rs` |
| T5 Linux packages | `build-deb.sh`, `test-deb.sh`, both desktop files |
| T6 Mac: index, address scheme, Settings, uninstall | `SwitchyardApp.swift`, `Info.plist.in`, `SettingsView.swift` (also changed by `feat/macos-settings`), `uninstall.sh` |
| T7 Mac: the App Intents trial, then the intents | `Makefile`, `build-pkg.sh` |
| T8 Docs: design.md, a page, release notes | `docs/design.md` |

## Our calls that the owner should hear of

| Call | If it is wrong |
|---|---|
| The search only opens; it never answers Yes or starts an agent. | One more click for a yes. "Answer Yes to NAME" could follow as a second action on a line, as the jump field has it. |
| Names of agents are on by default; Inbox titles are off. | Names show on a shared screen while the owner types. One switch. |
| "New agent: TEXT" needs the word "agent" or "yard" first. | Two more words to type. Without it every search offers a new agent. |
| On the Mac, plain Core Spotlight first, App Intents after a trial. | "New agent" from Spotlight comes later, or not while the app is built without Xcode. |
| The matcher moves into Core for the launcher; the three jump fields keep their own. | Four matchers until the jump fields are moved over, which is a refactor of its own. |

## Facts
Read on 2026-12-26.

- KRunner: the interface file installed here with Plasma 6.6.7 (`kf6_org.kde.krunner1.xml`), runner files in `/usr/share/krunner/dbusplugins`, keys at https://develop.kde.org/docs/plasma/krunner/metadata/
- GNOME: the provider file, five methods, three results for each app, switched by the owner in Settings: https://developer.gnome.org/documentation/tutorials/search-provider.html
- `IndexedEntity` from macOS 15.0; "Apple Intelligence can also apply your app's indexed content to other system experiences like Siri": https://developer.apple.com/documentation/appintents/making-app-entities-available-in-spotlight
- `CSSearchableIndex` from macOS 10.11, its delete calls, "modify it only from your signed app or app extension": https://developer.apple.com/documentation/corespotlight/cssearchableindex
- Actions of an app run from Spotlight since macOS 26: https://developer.apple.com/videos/play/wwdc2025/260/ (a search result's summary, not the page).
- Alfred: https://www.alfredapp.com/help/workflows/inputs/script-filter/json/ . Raycast: https://github.com/raycast/script-commands

## Not verified

- That KRunner starts a D-Bus runner through its service file when it is not running. If not, the helper starts at login instead.
- That the window comes to the front on GNOME under Wayland: `ActivateResult` gives a time, not an activation token.
- That an ad hoc signed app may write a Spotlight index, and what "signed" means there. Must be tried with the released package.
- That the metadata tool can be run outside Xcode's build, and whether App Intents need an entitlement or a Developer ID.
- What an Apple Developer ID costs today, and that the Mac drops an app's index entries when the app is deleted.
- Whether KRunner keeps typed words in its history, and whether Alfred's workflows need its Powerpack.
- GNOME Shell is not installed on this computer; nothing of GNOME was tried.
