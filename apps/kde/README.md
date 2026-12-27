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
- A widget draws above QML, so while any dialog is open (`Brand.overlayCount`) the widget is hidden, not closed.
- For the same reason the panel over the terminal is shown by masking the widget (`TerminalSlot.coveredWidth`): the
  terminal keeps its size, so its columns and rows never change. After a mask change its widgets are repainted, because
  with the GPU composing the window an uncovered part otherwise stays black. Menus, tooltips and drop-downs are cut
  out of the mask in the same way (`MainWindow::uncoverPopups`), and a click on the terminal closes them.
- Konsole deletes its part when the program exits; `TerminalHost` holds a `QPointer`, notices, and the UI shows a
  one-row "terminal ended, Open again" bar.
- `kde_terminal_interface.h` ships with `libkf6parts-dev`; the part is loaded with `KParts::PartLoader`.
- If `konsole-kpart` is missing the Terminal tab says so (a real error state), nothing crashes.

Tests that prove it: `tst_terminal` (programs run inside the part, switching keeps the same pids) and `tst_qml`
(terminal occupies more than 70% of window height and 75% of its width; two agents attach once each).

## Layout

Sidebar (New agent, search, Inbox, Questions, Plan, agents grouped Waiting on me / Running / Review / Done, "Tools",
Settings, Core status) and a focus pane. "Tools" holds the pages opened now and then; it is closed at first, remembered,
and opens for its own page. Hosts is in Settings. The agent page is: one header row, at most one banner row (interrupted, terminal,
credentials, question, waiting, failed, preparing, review), then the terminal with a thin strip of icons on its right.
Files, Environment, Servers, Log bundles, Pull request, Brief, Diff, Rules, Info and Workers open in a panel over the
terminal (`AgentPanel.qml`, listed in `AgentPage.qml`); the branch or folder and the source are at the top of Info.
A turn that ended with nothing asked ("Finished, your turn") is listed below the agents that ask, is teal where
they are orange, and is not counted on the task bar or tray icon.
Failed agents are grouped under Running so they stay visible. Primary buttons are Signal Orange with Carbon
Black text (`PrimaryButton.qml`); orange is never used with white text.

All screens of design 12.5 exist and are wired: Inbox, Send-to-agent sheet, New-agent sheet (repo, existing
folder, scratch), Agent (terminal and every panel), Settings
(General, Sources, Repositories, Credentials, Hosts, Finishing work, Templates, Obsidian export, Telemetry, Disk). Each screen has
disconnected, empty and error states. When Core is unreachable the app offers "Start Switchyard Core"
(`systemctl --user start switchyard-core.service`, argv, no shell) and shows the error output if it fails.

Agents run as in your own terminal: the app has no approvals, policies, consent dialogs or unlock prompts, and each
agent follows only its own global and repository Claude or Codex configuration. An agent that waits for you is shown as
waiting, Core's `waiting_on_you` notice raises a notification that opens its terminal, and you answer it there.
Connector tokens (`connectors.set_token`) go through a masked, write-only field that is cleared on send and never read
back or logged. Older Cores without `connectors.*` are handled (feature shown as unsupported, no error).

Settings > Credentials lists credentials every agent can use (`credentials.list`, `save`, `delete`): name, store (KDE
Wallet, Secret Service, AWS Secrets Manager, 1Password or an AWS role), environment variable and reference. A value typed
there is only sent with the save, never shown again or kept.

## Colours

The app always wears its own two KDE colour schemes (`data/colors/`, built in as resources), never the Plasma
scheme. `themeapplier.*` names the file in `KDE_COLOR_SCHEME_PATH` (a copy in the app's cache directory, so KWin can
colour the title bar) and sets the palette from it; Kirigami and Breeze read the same file. The Theme setting's
System follows the desktop's light or dark, live, through the settings portal: Plasma's platform theme stops
reporting it to Qt once an application has colours of its own. The Konsole terminal keeps the user's profile colours.

## Skills and plugins, and keeping state

The sidebar has a Skills & Plugins page (design 12.6): one list for Claude Code and Codex with CLI, kind, scope
and text filters, a detail view (version, source, files, parent plugin, rendered SKILL.md or README), turn on/off,
install from a marketplace, update, remove and marketplace management. `can_toggle` and `can_remove` are respected; anything with `runs_code` (or a marketplace plugin that cannot say)
is called out plainly before it is confirmed, and every change says running agents pick it up after a restart.
Each agent's Info panel lists what that agent sees (`extensions.list` with `session_id`). Markdown from third
parties goes through `sy::sanitizeMarkdown`: images are replaced by their alt text, HTML is escaped, and links open
only after a click and only for http, https and mailto.

The view is restored after quit and reopen (`ViewState`, a small INI in the config directory): the open agent or
page, filters, sidebar width and window geometry. A saved agent that is gone falls back to the
first agent waiting on you. Closing the window hides to the tray and every agent keeps running (without a tray it counts as Quit). Quitting asks first when agents
are working, then stops them; Core brings them back by itself when the app opens again.

## Failures

A failed agent shows its whole `failure_reason` with Retry, and Discard unless it is a scratch agent. A terminal that
ends offers Open again.

## Updates

Core finds and installs new versions (docs/api.md "Updates"); the app only shows them. A quiet banner at the top of the
window says "Switchyard X is available" with Update Now, What's New (the notes go through the same safe Markdown path as
other third-party text), Open Release Page (https only) and Later (hides it until the app restarts or a newer version
appears). Settings > General has the version, when Core last looked, Check Now and the automatic-check setting
(`check_for_updates`, saved with the other settings). A tray entry offers the same. A Core without `updates.*`
shows none of this and no error.

While updating the banner shows the download percent, then "Installing... Your system asks for your password." with the
actions off. A failure shows Core's plain error and Try Again. A `blocker` replaces Update Now with its text and the
release page. If the connection drops while installing, the window says "Switchyard is restarting..." for about 90 s
before the normal disconnected page.

After reconnecting the app compares its own compiled-in version with Core's `current_version` (numeric, QVersionNumber).
Core newer and Update Now was pressed in this run: the app starts the installed executable and quits, once per version
(the version is stored in the view state file, so a failed update cannot make it restart in a loop). Core newer
otherwise: "Switchyard was updated to X" with Restart Switchyard. The executable path is read at startup, because on Linux
the replaced file shows as "... (deleted)" afterwards. A second start of the app asks the running one to show its window
(or to open the place it was given) over D-Bus and ends (`src/app/singleinstance.cpp`, tested by `tst_instance`). The decisions live in `AppController`; try the flow by hand with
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
docker build -f apps/kde/Dockerfile.build --target verify .           # one-shot build + all tests (full.yml)
docker build -f apps/kde/Dockerfile.build --target critical .         # the pull request check (ci.yml): critical tests only
```

The image is pinned to `ubuntu:26.04` (digest too). The build tree lives in the named volume
`switchyard-kde-build-cache`, because Docker on macOS bind-mounts a case-insensitive filesystem where the QML
module directory `Switchyard` collides with the `switchyard` executable.

Tests: `tst_wire` (serde-shaped JSON), `tst_client` (socket client vs a fake server), `tst_models`,
`tst_controller` (controller vs a stateful fake Core, `src/testing/fakedaemon.*`), `tst_terminal`,
`tst_markdown`, `tst_restore`, `tst_qml` (compiles every QML file, tours every screen and panel, and fails on any QML warning),
and those of the features added since 0.1.20, among them `tst_servers`, `tst_tunnels`, `tst_calendar`, `tst_telemetry`,
`tst_limits` and `tst_questions`.
`apps/kde/scripts/e2e-core.sh` runs the app (`tests/tst_e2e_direct.cpp`) against the real `switchyard-core` built from this repo
(Rust in a container, `SWITCHYARD_DIRECT_TERMINAL=1`), with a temporary HOME, data dir and socket and `scripts/fake-agent.sh` as the agent,
in real Konsole parts through the real `yard run`: create agents, type, open the diff, quit and reopen, crash the app, kill Core. It found two bugs the fake
could not: a tab switch saved the previous tab, and the Diff view never refreshed.
`build/bin/switchyard-fake-core <socket>` serves demo data so the app can be tried without the Rust daemon:
`switchyard --socket <socket>`.

## Packaging contract

`cmake -S apps/kde -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DBUILD_TESTING=OFF` then
`DESTDIR=... cmake --install build` installs `/usr/bin/switchyard`, the desktop file
`com.rcsslabs.switchyard.desktop`, the scalable icon, `switchyard.notifyrc` (DesktopEntry matches the desktop id)
and AppStream metainfo. `runtime-depends.txt` lists the runtime packages `dpkg-shlibdeps` cannot discover.
Both this app (`switchyard-kde`) and the GNOME app own `/usr/bin/switchyard`; install one.

## Not verified on a real desktop

Konsole colours/profile, KStatusNotifierItem and KNotification rendering on Plasma, Wayland
behaviour, icon theme rendering (the container has no icon theme, so chip icons are blank in screenshots) and the
real Core are untested here.

Screenshots in `apps/kde/screenshots/` are a few representative ones (Breeze light and dark). Regenerate all of
them with `SY_COLOR_SCHEME=light|dark SY_SCREENSHOT_DIR=... tst_qml`.
