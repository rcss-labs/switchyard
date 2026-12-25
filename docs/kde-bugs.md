# KDE app: bugs to fix

Found on 2026-12-25 in version 0.1.19 (Kubuntu 26.04, Plasma 6.6, Wayland) by reading `apps/kde`, its screenshots and the runtime log.
Paths are under `apps/kde/src/`. **Run** marks what was found by reading and still needs to be reproduced in the running app.

## 1. Fix first: things that do not work

- [ ] **Failures are silent everywhere.** Nothing listens to `AppController::errorMessage`, so failed Retry, connector check and disconnect, pin, collisions and circles show nothing. `app/appcontroller.h:433`
- [ ] **Another agent's terminal can appear on this agent's page**, and typing can reach it, after a panel opens or the window is resized. `app/mainwindow.cpp:209`. Run
- [ ] **The terminal is visible but takes no keys** after coming back from another page or closing a dialog. `app/terminalbridge.cpp:120`. Run
- [ ] **"Try again" does not try again** after "Could not attach": it only removes the message. `app/terminalbridge.cpp:162`
- [ ] **One agent's attach error shows on other agents** that have no terminal. `app/terminalbridge.cpp:146`
- [ ] **A click beside a dialog closes it and loses what was typed** (New agent, Add repo, templates). `qml/SyDialog.qml:5`
- [ ] **"Start agent" seems dead when Core refuses:** the error is below the visible part of the form. `qml/AgentSheet.qml:423`
- [ ] **Quit in the tray does nothing** while the window is hidden and agents work: the question opens in the hidden window. `app/mainwindow.cpp:250`
- [ ] **Starting Switchyard again starts a second copy**, with a second tray icon and double notifications. `app/main.cpp:14`
- [ ] **A left click on the tray icon does nothing.** `app/mainwindow.cpp:68`. Run
- [ ] **A message that was closed once never comes back** (Inbox, Skills), so later errors are hidden. `qml/InboxPage.qml:190`, `qml/SkillsPage.qml:153`
- [ ] **The inbox list jumps to the top on every change.** `app/appcontroller.cpp:466`, `models/listmodels.h:36`. Run
- [ ] **"Tell the agent" in Files:** editing the text moves the keyboard to a second copy of the field above the terminal. `qml/AgentNotices.qml:19`
- [ ] **Menus, tooltips and drop-downs are hidden behind the terminal** where they cross it. `qml/Sidebar.qml:177`, `qml/AgentHeader.qml:32`, `qml/CollisionCard.qml:72`. Run

## 2. Other things that do not work well

- [ ] Settings edits are dropped on quit without a question; there is no sign of unsaved changes and no Revert. `qml/SettingsPane.qml:44`
- [ ] Settings refill while you type: the cursor jumps and half-filled account rows vanish. `qml/GeneralPane.qml:53`, `qml/InsightSettings.qml:14`
- [ ] Settings keeps the scroll position between tabs, so a short tab can open blank. `qml/SettingsPage.qml:66`. Run
- [ ] Credentials: Edit and Add open a form below the list, out of view. `qml/CredentialsPane.qml:86`
- [ ] Hosts: Add host shows no progress and can be sent twice. `qml/HostsPane.qml:61`
- [ ] Finish asks for a pull request for scratch and folder agents. `qml/FinishDialog.qml:15`
- [ ] Link to ticket clears the Inbox filters. `qml/LinkTicketDialog.qml:12`
- [ ] No folder chooser for repo path, worktree root and graduate destination. `qml/AgentsPane.qml:74`, `qml/GraduateDialog.qml`
- [ ] Tray "Show" and "Jump to" do not raise a minimised or covered window on Wayland. `app/mainwindow.cpp:227`. Run
- [ ] The tray menu can have a second Quit that skips stopping agents. `app/mainwindow.cpp:68`. Run
- [ ] Notifications can be rejected as "too many similar", then nothing shows (in the log); the source of the duplicates is not known yet. `app/mainwindow.cpp:419`. Run
- [ ] "Finished" and "failed" notifications vanish after 5 seconds and leave no history. `app/mainwindow.cpp:430`
- [ ] The whole terminal is copied to an image every 300 ms, also when nothing changes: constant load. `app/terminalhost.cpp:38`
- [ ] The terminal stays hidden until restart if a panel's dialog is destroyed while open. `qml/SyDialog.qml:14`. Run
- [ ] A question opened from a notification can leave the keyboard in the terminal. `app/terminalbridge.cpp:24`. Run
- [ ] A click on the terminal does not close the question dropdown. `app/mainwindow.cpp:198`
- [ ] Retry and Continue errors stay on screen for other agents. `qml/AgentPage.qml:133`, `qml/AgentBanner.qml:36`
- [ ] Skills: the list and the detail reload and lose their place after each change. `qml/SkillsPage.qml:221`. Run
- [ ] Teach stays on "Looking…" after a failed load. `qml/TeachPage.qml:98`
- [ ] Text from others is shown as markup, so remote images could load. `qml/InfoTab.qml:186`, `qml/ExtensionDetail.qml:140`
- [ ] Disabled "Open folder" and "Open in editor" never say why. `qml/AgentHeader.qml`, `qml/FilesTab.qml:116`. Run
- [ ] "Stop following" removes the Pull panel but the app still counts it as open. `qml/AgentPage.qml:17`
- [ ] Marketplaces: the typed source is cleared even when Add fails. `qml/MarketplacesDialog.qml:49`
- [ ] Enter does not submit the smaller dialogs. `qml/DialogButtons.qml:6`. Run
- [ ] The agent drop-down lists "claude" and "codex" instead of the names. `qml/AgentSheet.qml:362`, `qml/GeneralPane.qml:113`
- [ ] The log reader has no Choose button. `qml/LogReaderPage.qml:56`
- [ ] Binding loop on Settings (in the log); no visible effect known. `qml/SettingsPage.qml:24`

## 3. Layout

- [ ] **Dialog buttons touch the right and bottom border** (five dialogs, measured gap 0). `qml/AgentSheet.qml:428`, `StartSheet.qml:216`, `TemplateDialog.qml:30`, `SearchIndexDialog.qml:16`, `UnsavedGuard.qml:45`
- [ ] **Sidebar, header and panel strip buttons sit 4 px from the edges.** `qml/Sidebar.qml:42`, `qml/AgentHeader.qml:16`, `qml/AgentPanelStrip.qml:17`
- [ ] **About 13 fixed sidebar rows squeeze the agent list** on a low window. `qml/Sidebar.qml:40`
- [ ] **Settings: each box aligns its labels differently,** there is no space at the top, and Save scrolls away. `qml/GeneralPane.qml:71`, `qml/SettingsPage.qml:57`
- [ ] **Every page has its own header, margins and background.** Needs one shared page header.
- [ ] Sidebar rows differ in height and icon size; some icons are coloured, others not. `qml/Sidebar.qml:120`
- [ ] Inbox banners touch the window edge, and the toolbar wraps unevenly. `qml/InboxPage.qml:150`, `:183`
- [ ] Long diff lines are cut off and cannot be read. `qml/DiffTab.qml:38`
- [ ] Terminal error text is dark on black in the light theme. `qml/TerminalTab.qml:20`
- [ ] A long failure reason pushes the terminal away. `qml/AgentPage.qml:90`
- [ ] Panel contents do not line up with the panel title. `qml/AgentPanel.qml` and every tab
- [ ] Rules squeezes two columns into a narrow panel. `qml/RulesTab.qml:24`
- [ ] Header buttons can run off the edge at middle widths. `qml/AgentHeader.qml:12`. Run
- [ ] Bars and notes with too little room around them. `qml/AgentNotices.qml:55`, `InfoTab.qml:155`, `CopyRemovedBar.qml:13`, `TerminalTab.qml:50`
- [ ] Skill detail overflows in a narrow window. `qml/ExtensionDetail.qml:42`. Run
- [ ] Account rows in Settings wrap unevenly. `qml/InsightSettings.qml:38`. Run
- [ ] Credential "Value" is out of line with the other fields. `qml/CredentialsPane.qml:92`
- [ ] Inbox rows without a link lose most of the room for their title. `qml/InboxRow.qml:145`
- [ ] Search snippets are cut through a line; Search and Teach hug the left while other pages are centred. `qml/SearchPage.qml:117`, `:149`, `qml/TeachPage.qml:26`
- [ ] Branches: the copy button sits under the scrollbar. `qml/BranchesPage.qml:142`. Run
- [ ] The skills list has no scrollbar. `qml/SkillsPage.qml:215`
- [ ] The sidebar's resize handle is only 4 px wide. `qml/MainView.qml:79`
- [ ] Tooltips of the panel strip can land in the wrong place. `app/terminalbridge.cpp:98`. Run
