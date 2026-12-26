# Switchyard in the desktop's search

**Status.** Chosen by the owner on 2026-12-26 as one of the next integrations. Reviewed against the code on 2026-12-26 and to be built: the owner said to build what passes review, with the suggested answers. The owner's answers: names of agents on by default and Inbox titles off; the search never answers or starts anything; on the Mac, App Intents only if they need neither Xcode's build nor a Developer ID, else plain Spotlight, else only the address scheme. Everything else here is **our call**; the calls that matter are listed at the end, and what the review changed is in "Changed in review". The plan is `docs/superpowers/plans/2026-12-26-launcher.md`.

## What the owner gets, and why

The owner types in KRunner, in GNOME's overview or in Spotlight and finds an agent by its name, ticket key, project or branch. Return opens Switchyard on that agent. "agent fix the login" opens the New agent form with that text filled in. A line says how many agents wait.

Today this needs the window first: the jump field lives inside it.

## Goals
- Find an agent and go to it from the desktop's own search, on all three desktops.
- Open the New agent form from there, with the typed words as its task (on the Mac from Spotlight only with outcome A of the trial below).
- See that agents wait, and go to them.
- Work while the app is closed, as far as that is honest (see "Which half runs").
- One switch for whether names of agents reach the desktop's search.

## Not goals

- Answering a question, finishing an agent or anything else that acts, from the search. The search opens; the app acts.
- Search in old conversations (`search.query`). That stays in the app.
- An extension in Raycast's store or an Alfred workflow. The Mac's address scheme below is the door for a small script later.
- An address scheme on Linux. Nothing there needs one: KRunner and GNOME go through the helper.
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
| **B. A small helper on Linux, the app on the Mac (recommended).** One new program, `switchyard-launcher`, speaks both Linux search protocols and asks Core. The Mac app has an address scheme and, as far as a trial allows, a Spotlight index. | One new crate and one new Core method. The Mac differs from Linux in what works while the app is closed. |
| **C. Address scheme only.** `switchyard://…` on all three, and the owner wires up KRunner web shortcuts, Raycast or Alfred. | Half a day. No search by name: the owner must know the id. Not what was asked for. |

**Recommendation: B.** A helper runs only while the owner searches and needs no change to how the apps start. On the Mac only the signed app may write its Spotlight index, so the work belongs in the app.

**The Mac starts with a trial, because two things there are in doubt.**

- Apple's tool that makes the metadata for App Intents runs as a step of Xcode's build; a plain `swift build` does not run it (Apple Developer Forums, threads 759160 and 766501). Our app is built with `swift build` and signed ad hoc.
- A report of June 2026 says that on macOS 27 items written with plain Core Spotlight (`CSSearchableItem`) are stored but not shown by Spotlight, while entities of App Intents (`IndexedEntity`) are shown (Apple Developer Forums, thread 835514; no answer from Apple). Our release machine runs macOS 26 (see "Trial result"); the owner's Mac may be newer.

So a trial of three hours, with a throwaway app built and signed as ours is, comes before any Mac code, and picks one of three outcomes by the owner's rule:

| Outcome | When | What the Mac gets |
|---|---|---|
| **A. App Intents** | The metadata tool can be run from the Makefile after `swift build`, and Spotlight lists an entity and runs an intent of the ad hoc signed app, with no Developer ID and no entitlement. | Agents as `IndexedEntity`, `OpenAgentIntent`, `NewAgentIntent`, the address scheme. |
| **B. Plain Spotlight** | Not A, and Spotlight shows items of a `CSSearchableIndex` written by the ad hoc signed app and hands Return back to it. | The index of agents and the address scheme. No "New agent" from Spotlight. |
| **C. Address scheme only** | Neither. | `switchyard://…`, no section in Settings, and the owner hears why. |

The address scheme and the pure part (what the items are, what an address means) are the same in all three and are built without waiting for the trial.

### Trial result

Run on 2026-12-26 as a job on the runner `switchyard-mac`, with nobody at the screen: a virtual machine with macOS 26.6.2, Swift 6.3.3 and only the command line tools, no Xcode. This is the machine that builds the releases.

| Question | Answer |
|---|---|
| An ad hoc signed app gets `switchyard-trial://agent/x`, running and closed | Yes. |
| It writes items to a `CSSearchableIndex` of its own name, finds them with `CSSearchQuery`, and deletes them all | Yes, each without an error; no entitlement or Developer ID was asked for. |
| The metadata of App Intents after `swift build` | No. `appintentsmetadataprocessor` is not in the command line tools; it comes with Xcode. |
| What Spotlight's window shows, and whether Return hands the item to the app | Not seen: nobody looked, and indexing is off on that machine. |

**Outcome: not A.** The releases are built without Xcode, and the owner's rule is no App Intents when they need it. **B is built, and not yet confirmed**: the index is accepted, but nobody has seen an item in Spotlight, and the report about macOS 27 stands. Until somebody has looked on the owner's Mac, the guide promises only the address scheme. If the look finds nothing, this becomes outcome C and the index and its section in Settings are taken out.

## Which half runs

| App | Core | Linux | Mac |
|---|---|---|---|
| open | runs | Everything. Return hands the place to the running window. | Everything. |
| closed | runs | Everything. Return starts the app on that place. The agents come back then, as at every start. | Outcomes A and B: agents are found from the index as it was when the app closed. "New agent" only with outcome A. Outcome C: nothing. |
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
- "Questions" with its count is listed below the agents whenever an agent that was found, or any agent after "yard", waits.
- GNOME shows the same two parts, the second below the name. Spotlight shows the name with its key, and below it the project and the branch: no state, which would be stale as soon as the app closes.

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
- On the Mac the first switch has one more line: "The names are stored in this Mac's search index. Apple says Apple Intelligence and Siri can use what is in it." With outcome C the Mac has no such section.
- With the first switch off, the search offers only "New agent", "Questions" (with no count) and "Open Switchyard".

## Data, calls and storage

**Core (all additive).**

- `launcher.query {words, limit?}` answers `{entries: [{kind, id?, title, note, waiting}]}`. `kind` is `agent`, `item`, `new`, `questions` or `open`. One matcher in Rust with the rules of the jump field; it applies the two switches. `limit` is 6 unless given, at most 20. `words` is at most 200 characters. Only the owner's own programs on Core's socket may call it; a host's link may not (as for every method that is not of the link).
- `Settings.launcher`: `{agents: bool, inbox: bool}`.
- Capability `launcher`.
- An entry never carries a question's text, a command, a body or a path. `title` is at most 120 characters, without control characters.

**The helper** (`crates/launcher`, binary `switchyard-launcher`, in both Linux packages).

- Owns the name `com.rcsslabs.switchyard.Launcher`. Started by D-Bus through a service file; ends after 60 seconds without a call.
- `/krunner` speaks `org.kde.krunner1`: `Match`, `Run`, `Actions` (none), `SetActivationToken`, `Teardown`.
- `/search` speaks `org.gnome.Shell.SearchProvider2`: `GetInitialResultSet`, `GetSubsearchResultSet`, `GetResultMetas`, `ActivateResult`, `LaunchSearch`.
- Each call is one `launcher.query` on Core's socket, held open while the helper lives, with 300 ms to answer.
- Return starts `switchyard` with the place in the environment (`SWITCHYARD_OPEN`: `agent:ID`, `ask:ID`, `new`, `questions`, `item:ID`, `show`; `SWITCHYARD_OPEN_TEXT`) and KRunner's activation token. The helper starts nothing for an id that is not one of these places.
- KRunner's `Run` carries only the id of the line, not what was typed. So the helper keeps, in memory, the text of the one "New agent" line it last offered, until a few seconds after `Teardown`: on Wayland KRunner sends `Teardown` before `Run`. It does not end while it keeps one, for 10 minutes at most. GNOME sends the words again with `ActivateResult`. Beyond that it stores nothing, and it writes no typed words to a log.
- D-Bus through `zbus` (MIT; the GNOME app already ships 5.19.0 through its tray).

**The Linux apps** read `SWITCHYARD_OPEN` at start. A second start hands the place to the running app and ends: KDE through a new method `Open(place, text, token)` beside `Show`, GNOME through one new app action. A place of an unknown kind only shows the window.

**Files in the packages.**

- KDE: `/usr/share/krunner/dbusplugins/com.rcsslabs.switchyard.desktop` (`X-Plasma-API=DBus`, service, path, `X-Plasma-Runner-Min-Letter-Count=2`).
- GNOME: `/usr/share/gnome-shell/search-providers/com.rcsslabs.switchyard.search-provider.ini` (`DesktopId`, `BusName`, `ObjectPath`, `Version=2`).
- Both: `/usr/share/dbus-1/services/com.rcsslabs.switchyard.Launcher.service`.

**The Mac app.**

What follows about the index holds for outcomes A and B; with A an item is an entity of App Intents, with B a `CSSearchableItem`.

- A Spotlight index with a name of its own. One item for each agent that is not removed: name with key as title; project and branch as description. Inbox items only with the second switch.
- Kept in step with `session_changed` and `session_removed`, and compared whole at every start.
- Switching off deletes every item and waits for the Mac to confirm before the switch shows off.
- `uninstall.sh` runs the app once with `--clear-search-index` before it removes it.
- The address scheme `switchyard://agent/ID`, `switchyard://ask/ID`, `switchyard://item/ID`, `switchyard://new?text=…`, `switchyard://questions`, on the Mac only. It takes the same places and nothing else: no project, tool, template or option. A New agent form that an address filled in says so above the text: "Filled in from a link. Read it before you start."
- **Not on Linux.** A scheme handler there gets the address as an argument of the command (`Exec=switchyard %u`), which puts its text on a command line, and nothing on Linux would use it.

**An older Core** does not know `launcher.query`. The helper then offers only "Open Switchyard" after "yard". The Mac app needs no new method.

## Safety

- **No new barrier, and none claimed.** Whatever the helper tells, Core's socket already tells any program of the owner.
- **One new opening, said plainly.** The helper answers on the session bus. A sandboxed program (Flatpak, Snap) that may talk to that name could read names of agents, though it cannot reach Core's socket. It can read no more than names, and can make the app open a place, not act.
- **The helper has no method that acts.** It cannot start, answer, finish or change a setting. The Mac's address scheme cannot either: a web page may open `switchyard://new?text=…`, and all it gets is a form the owner must still send, marked as filled in from a link. The text is shown as text, cut at 2,000 characters, without control characters.
- **A text that came with a place is sent nowhere by itself.** The New agent form normally asks Claude Code or Codex for a fitting repository while the owner types; for a text from the search or from an address it waits until the owner edits the text or presses a button. (Added in the review of the KDE part.)
- **An `item:` place is a click on that item in KRunner and GNOME**: the app marks it seen, reads it from its service and, when the owner has the ticket check on, runs that check. **On the Mac it only shows the Inbox**, because a web page can hold such an address: no fetch, no seen mark, no check. (Final review.)
- **A held key answers nothing.** An agent that waits opens at its question with its keys off for half a second, and a terminal drops repeated keys for as long. (Final review.)
- **`SWITCHYARD_OPEN` is no barrier either.** Any program of the owner can set it; it opens a place and nothing more, and an app that reads a place it does not know only shows its window.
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
- **Mac:** the items that sessions and switches give; addresses, also bad ones; off deletes all. These are pure Swift and run on Linux. Spotlight itself is not automated.
- **One table for all four readers of a place** (helper, KDE, GNOME, Mac): a fixture of good and bad places and addresses in `crates/proto/tests/fixtures/launcher.json`.
- **Packages:** `test-deb.sh` finds the helper, the service file and the one file of its desktop, and validates them.
- **Done when** those pass and the owner has, on each desktop, found an agent with the app open and closed, opened the New agent form from the search, and switched names off and seen them gone. On the Mac this is as far as the trial's outcome goes: with B the form is opened by an address, with C the agent too.

## Size

Ten tasks and a trial; the plan has them in full. The contract and the Mac's trial first; then Core, the helper, KDE, GNOME, the packages, the Mac's pure part and the docs side by side; the Mac app after the trial; one run on the Mac at the end, together with the other features.

| Task | Files it shares with other work |
|---|---|
| S The Mac's trial | none (a throwaway app outside the tree) |
| T0 The contract | `crates/proto` (`lib.rs`, one field in `model.rs`), `crates/core` (`call.rs`, `engine/mod.rs`: one line each), `docs/api.md`, `Cargo.toml`, `Cargo.lock` |
| T1 Core: the matcher | none (a module of its own) |
| T2 The helper | none (a crate of its own) |
| T3 KDE: `Open`, the section in Settings | `singleinstance.*`, `main.cpp`, `mainwindow.cpp`, `wire.*`, one line in the General pane |
| T4 GNOME: the action, the section in Settings | `main.rs`, one line in `settings.rs` |
| T5 Linux packages | `build-deb.sh`, `test-deb.sh`, the workflows that build the binaries |
| T6 Mac: the pure part | `Models.swift`, the stand-in Core |
| T7 Mac: index or intents, address scheme, Settings, uninstall | `SwitchyardApp.swift`, `Info.plist.in`, one line in `SettingsView.swift` (also changed by `feat/macos-settings`), `uninstall.sh`, with outcome A the `Makefile` |
| T8 Docs: design.md, a page, release notes | `docs/design.md` |

## Our calls that the owner should hear of

| Call | If it is wrong |
|---|---|
| The search only opens; it never answers Yes or starts an agent. | One more click for a yes. "Answer Yes to NAME" could follow as a second action on a line, as the jump field has it. |
| Names of agents are on by default; Inbox titles are off. | Names show on a shared screen while the owner types. One switch. |
| "New agent: TEXT" needs the word "agent" or "yard" first. | Two more words to type. Without it every search offers a new agent. |
| On the Mac a trial of three hours picks App Intents, plain Spotlight or only the address scheme (the owner's rule). | With B, no "New agent" from Spotlight; with C, no agents in Spotlight at all while the app is built without Xcode and signed ad hoc. |
| No address scheme on Linux. | A script on Linux cannot open an agent by an address; it can set `SWITCHYARD_OPEN` and start `switchyard`. |
| The Mac's index holds no state of an agent. | Spotlight does not say which agent asks; the app does, once open. |
| The matcher moves into Core for the launcher; the three jump fields keep their own. | Four matchers until the jump fields are moved over, which is a refactor of its own. |

## Changed in review

Reviewed on 2026-12-26 by a reader who did not write this, against the code, `docs/design.md`, `docs/api.md` and the pages under "Facts".

- **The Mac's order is turned round.** The design built plain Core Spotlight first and tried App Intents later. A report says plain items are not shown on macOS 27, so the trial comes first and has three outcomes.
- **No address scheme on Linux.** The design added `MimeType=x-scheme-handler/switchyard` to desktop files whose `Exec` takes no address, so it could not have worked; made to work, it would have put text on a command line, which "Must not happen" forbids.
- **KRunner's `Run` does not carry the typed words.** "It stores nothing" could not be kept for "New agent: TEXT": the helper remembers that one text until a few seconds after `Teardown` (corrected while building: KRunner 6.24 on Wayland sends `Teardown` before `Run`).
- **The Mac's items carry no state.** Agents stop when the app quits, so "running" in a closed app's index would be false.
- **A form filled in by an address says so.** A link on a web page can put words there; the owner should know before pressing Start.
- **KRunner starts the helper by itself**: moved from "Not verified" to "Facts".
- Added: the limit on `words`, the place `show`, the fixture all four readers of a place are tested with, who may call `launcher.query`.

## Facts
Read on 2026-12-26.

- KRunner: the interface file installed here with Plasma 6.6.7 (`kf6_org.kde.krunner1.xml`), runner files in `/usr/share/krunner/dbusplugins`, keys at https://develop.kde.org/docs/plasma/krunner/metadata/
- GNOME: the provider file, five methods, three results for each app, switched by the owner in Settings: https://developer.gnome.org/documentation/tutorials/search-provider.html
- `IndexedEntity` from macOS 15.0; "Apple Intelligence can also apply your app's indexed content to other system experiences like Siri": https://developer.apple.com/documentation/appintents/making-app-entities-available-in-spotlight
- `CSSearchableIndex` from macOS 10.11, its delete calls, "modify it only from your signed app or app extension": https://developer.apple.com/documentation/corespotlight/cssearchableindex
- KRunner does not look whether a runner's service runs when its name has no wildcard, "as it could be used with DBus-activation": `src/dbusrunner.cpp` of KRunner, https://invent.kde.org/frameworks/krunner . It sends `SetActivationToken` before `Run` only on Wayland and only when it has a token. `Config` is asked only of a runner with `X-Plasma-API=DBus2`; ours gives the letter count in its file.
- GNOME's provider file has the group `[Shell Search Provider]`; `ActivateResult` is `(s, as, u)`: id, words, time. The Shell must be restarted to see a new file (same page as above).
- Plain Core Spotlight items stored but not shown on macOS 27, `IndexedEntity` shown: https://developer.apple.com/forums/thread/835514 (June 2026, one reporter, no answer from Apple). To be settled by the trial.
- Actions of an app run from Spotlight since macOS 26: https://developer.apple.com/videos/play/wwdc2025/260/ (a search result's summary, not the page).
- Alfred: https://www.alfredapp.com/help/workflows/inputs/script-filter/json/ . Raycast: https://github.com/raycast/script-commands

## Not verified

- That KRunner's first `Match` waits long enough for the helper to start. Seen only in the source; if the first keystroke gets nothing, the next does.
- That the window comes to the front on GNOME under Wayland: `ActivateResult` gives a time, not an activation token.
- That an ad hoc signed app may write a Spotlight index, and what "signed" means there. The trial settles it.
- That the metadata tool can be run outside Xcode's build, and whether App Intents need an entitlement or a Developer ID. The trial settles it.
- That an ad hoc signed app may register an address scheme without a notarised package. The trial looks at it too.
- What an Apple Developer ID costs today, and that the Mac drops an app's index entries when the app is deleted.
- Whether KRunner keeps typed words in its history, and whether Alfred's workflows need its Powerpack.
- GNOME Shell is not installed on this computer; nothing of GNOME was tried. The check on GNOME is by the container's tests of the D-Bus interface and by the owner's look on a GNOME desktop.
