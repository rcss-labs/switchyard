# Switchyard for KDE (`apps/kde`)

Native Qt 6 / QML / Kirigami client of Switchyard Core for Kubuntu. It holds no state of its own: it talks
JSON-RPC to the Core socket (`docs/api.md`), mirrors `crates/proto` by hand (`src/client/wire.*`) and embeds
each agent's live terminal with the Konsole KPart. UI text says "agent", never "session".

## Terminal approach (the spike) and why

The Konsole KPart is a `QWidget`; it cannot be a QML item. The options were:

| Option | Verdict |
|---|---|
| qmltermwidget for Qt 6 | Rejected. A QML-native terminal, but not packaged for Qt 6 in Ubuntu 26.04, and it is a different emulator from the user's Konsole (profiles, fonts, colours, key bindings). |
| Pure QML app, terminal as a separate window | Rejected. Violates "the terminal takes most of the window". |
| **QWidget shell: one `QQuickWidget` for all chrome, and a `QStackedWidget` of Konsole KPart widgets placed over a QML placeholder** | **Chosen.** Works on Qt 6.10 / KF6 6.24 / Konsole 25.12, which are the Ubuntu 26.04 packages. |

How it works: the whole Kirigami UI is one `QQuickWidget` (`Kirigami.ApplicationItem`). The agent page contains a
`TerminalSlot` (a paint-nothing `QQuickItem`) that reports its window rectangle. `MainWindow` moves `TerminalHost`
(a sibling widget above the `QQuickWidget`) to exactly that rectangle. `TerminalHost` keeps **one Konsole part per
agent** and only switches the visible page, so switching agents never kills or restarts a terminal. The part runs
the argv from `sessions.attach_command` (`yard run <id>`, started by the app with its client id): the terminal's program is the agent's parent, Core asks for a terminal with `terminal_wanted`, and Quit stops every run (`runs.stop_all`) before the app goes. A Core without the `direct_terminal` capability gets a message in the terminal tab; there is no other way to run an agent.

Consequences, all handled:
- A widget draws above QML, so while any dialog is open (`Brand.overlayCount`) or another tab is showing, the
  widget is hidden, not closed.
- Konsole deletes its part when the program exits; `TerminalHost` holds a `QPointer`, notices, and the UI shows a
  one-row "terminal ended, Open again" bar.
- `kde_terminal_interface.h` ships with `libkf6parts-dev`; the part is loaded with `KParts::PartLoader`.
- If `konsole-kpart` is missing the Terminal tab says so (a real error state), nothing crashes.

Tests that prove it: `tst_terminal` (programs run inside the part, switching keeps the same pids) and `tst_qml`
(terminal occupies more than 70% of window height and 75% of its width; two agents attach once each).

## Layout

Sidebar (New agent, search, Inbox, agents grouped Waiting on me / Running / Review / Done, Hosts, Settings, Core
status) and a focus pane. The agent page is: one header row, at most one banner row (approval, plan ready,
question, credentials, failed, preparing, review), one row of tabs plus branch and source, then the terminal.
Failed agents are grouped under Running so they stay visible. Primary buttons are Signal Orange with Carbon
Black text (`PrimaryButton.qml`); orange is never used with white text.

All screens of design 12.4 exist and are wired: Inbox, Send-to-agent sheet, New-agent sheet (repo, existing
folder, scratch), Agent (all seven tabs), approvals (banner, tab, tray menu, notification actions), Settings
(General, Sources, Agents, Policies, Credentials, Hosts, Finish defaults, Obsidian export). Each screen has
disconnected, empty and error states. When Core is unreachable the app offers "Start Switchyard Core"
(`systemctl --user start switchyard-core.service`, argv, no shell) and shows the error output if it fails.

Admin methods ask KWallet to unlock first (`KWalletAuthenticator`), then call `admin.unlock`, cache the token
until it expires and retry once on -32002. Connector tokens (`connectors.set_token`) go through a masked,
write-only field that is cleared on send and never read back or logged. Older Cores without `connectors.*` are
handled (feature shown as unsupported, no error).

## Skills and plugins, and keeping state

The sidebar has a Skills & Plugins page (design 12.6): one list for Claude Code and Codex with CLI, kind, scope
and text filters, a detail view (version, source, files, parent plugin, rendered SKILL.md or README), turn on/off,
install from a marketplace, update, remove and marketplace management. Changes go through the KWallet unlock;
`can_toggle` and `can_remove` are respected; anything with `runs_code` (or a marketplace plugin that cannot say)
is called out plainly before it is confirmed, and every change says running agents pick it up after a restart.
Each agent's Info tab lists what that agent sees (`extensions.list` with `session_id`). Markdown from third
parties goes through `sy::sanitizeMarkdown`: images are replaced by their alt text, HTML is escaped, and links open
only after a click and only for http, https and mailto.

The view is restored after quit and reopen (`ViewState`, a small INI in the config directory): the open agent or
page, each agent's tab, filters, sidebar width and window geometry. A saved agent that is gone falls back to the
first agent waiting on you. Closing the window hides to the tray and every agent keeps running (without a tray it counts as Quit). Quitting asks first when agents
are working, then stops them; Core brings them back by itself when the app opens again.

## Sandbox notes, project hooks and failures

Sessions carry `known_gaps` (what the sandbox cannot cover), `outside_policy` (the repository's own hooks and MCP
servers), `uses_lfs`, `failure_reason` and `needs_project_consent`, all optional and read leniently. The New agent
and Send dialogs ask `policies.known_gaps {agent, host}` for the chosen agent and show the answer quietly before
Start; "method not found" (an older Core) means no list. The Info tab shows known gaps, what runs outside the policy
and an LFS note, each only when there is something to say. When `needs_project_consent` is true the app opens a
dialog listing every hook in full with three choices: Allow and start (`sessions.retry` with `trust_project_hooks`),
Start without the repository's Claude settings (`isolate_project`, which also ignores its CLAUDE.md and skills) and
Discard (`sessions.discard`, which Core accepts for scratch sessions and for agents that never started). Nothing is the
default button. A failed agent shows its whole `failure_reason` with Retry, and Discard unless it is a scratch agent.

`outside_policy` entries are any risky project setting (hooks, MCP servers, `statusLine = {...}`), shown in full in a scrollable
list. When `unreviewable_files` is not empty the dialog lists those reasons and offers only "Run without the project's
settings" (`isolate_project`) and Discard, never Trust (Core refuses it). While `plan_first` is set and `plan_approved` is
not, the Plan tab's Approve button stays reachable in every state (the agent is gated, also after an approval during planning).

An approval's optional `warning` (what approving really opens, for example a host opened to the agent's whole sandbox)
is shown in full under the approve and deny buttons, in the banner and on the Approvals card. A notification never
carries Allow or Deny for such a request, only Open. Approving a warned request restarts the agent in the same terminal (Core sends `restart` to `yard run`).
A terminal that ends offers Open again.

## Updates

Core finds and installs new versions (docs/api.md "Updates"); the app only shows them. A quiet banner at the top of the
window says "Switchyard X is available" with Update Now, What's New (the notes go through the same safe Markdown path as
other third-party text), Open Release Page (https only) and Later (hides it until the app restarts or a newer version
appears). Settings > General has the version, when Core last looked, Check Now and the automatic-check setting
(`check_for_updates`, saved with the other admin settings). A tray entry offers the same. A Core without `updates.*`
shows none of this and no error.

While updating the banner shows the download percent, then "Installing... Your system asks for your password." with the
actions off. A failure shows Core's plain error and Try Again. A `blocker` replaces Update Now with its text and the
release page. If the connection drops while installing, the window says "Switchyard is restarting..." for about 90 s
before the normal disconnected page.

After reconnecting the app compares its own compiled-in version with Core's `current_version` (numeric, QVersionNumber).
Core newer and Update Now was pressed in this run: the app starts the installed executable and quits, once per version
(the version is stored in the view state file, so a failed update cannot make it restart in a loop). Core newer
otherwise: "Switchyard was updated to X" with Restart Switchyard. The executable path is read at startup, because on Linux
the replaced file shows as "... (deleted)" afterwards. The app has no single-instance lock, so the new process simply
starts beside the old one, which quits right after. The decisions live in `AppController`; try the flow by hand with
`SY_FAKE_UPDATE=0.2.0 switchyard-fake-core <socket>`.

The app version comes from `[workspace.package]` in the root `Cargo.toml` when CMake can see it (it must be in the build
context, as in `Dockerfile.build` and `packaging/linux/Dockerfile.deb`); a copy of `apps/kde` alone falls back to the
literal in `CMakeLists.txt` and warns.

## Build and test (container only; the Mac has no Qt)

```sh
docker build -f apps/kde/Dockerfile.build -t switchyard-kde-build --target toolchain .
apps/kde/scripts/in-container.sh ./scripts/container-test.sh          # build + all tests, offscreen
SY_SCREENSHOT_DIR=/src/apps/kde/screenshots apps/kde/scripts/in-container.sh ./scripts/container-test.sh
apps/kde/scripts/in-container.sh ./scripts/check-install.sh           # install contract for packaging/linux
docker build -f apps/kde/Dockerfile.build --target verify .           # one-shot build + tests
```

The image is pinned to `ubuntu:26.04` (digest too). The build tree lives in the named volume
`switchyard-kde-build-cache`, because Docker on macOS bind-mounts a case-insensitive filesystem where the QML
module directory `Switchyard` collides with the `switchyard` executable.

Tests: `tst_wire` (serde-shaped JSON), `tst_client` (socket client vs a fake server), `tst_models`,
`tst_controller` (controller vs a stateful fake Core, `src/testing/fakedaemon.*`), `tst_terminal`,
`tst_markdown`, `tst_restore`, `tst_qml` (compiles every QML file, tours every screen and tab, and fails on any QML warning).
`apps/kde/scripts/e2e-core.sh` runs the app (`tests/tst_e2e_direct.cpp`) against the real `switchyard-core` built from this repo
(Rust in a container, `SWITCHYARD_DIRECT_TERMINAL=1`), with a temporary HOME, data dir and socket and `scripts/fake-agent.sh` as the agent,
in real Konsole parts through the real `yard run`: create agents, type, approve a command, open the diff, quit and reopen, crash the app, kill Core. It found two bugs the fake
could not: a tab switch saved the previous tab, and the Diff tab never refreshed.
`build/bin/switchyard-fake-core <socket>` serves demo data so the app can be tried without the Rust daemon:
`switchyard --socket <socket>`.

## Packaging contract

`cmake -S apps/kde -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=OFF` then
`DESTDIR=... cmake --install build` installs `/usr/bin/switchyard`, the desktop file
`com.rcsslabs.switchyard.desktop`, the scalable icon, `switchyard.notifyrc` (DesktopEntry matches the desktop id)
and AppStream metainfo. `runtime-depends.txt` lists the runtime packages `dpkg-shlibdeps` cannot discover.
Both this app (`switchyard-kde`) and the GNOME app own `/usr/bin/switchyard`; install one.

## Not verified on a real desktop

Konsole colours/profile, KWallet prompt, KStatusNotifierItem and KNotification rendering on Plasma, Wayland
behaviour, icon theme rendering (the container has no icon theme, so chip icons are blank in screenshots) and the
real Core are untested here.

Screenshots in `apps/kde/screenshots/` are a few representative ones (Breeze light and dark). Regenerate all of
them with `SY_COLOR_SCHEME=light|dark SY_SCREENSHOT_DIR=... tst_qml`.
