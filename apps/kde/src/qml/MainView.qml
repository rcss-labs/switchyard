import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Sidebar + focus pane (design 12.1).
Item {
    id: view
    objectName: "mainView"
    /// "inbox", "settings" or "skills" when no agent is selected. Kept in the controller so it is restored on restart.
    readonly property string section: app.section
    readonly property string settingsSection: app.settingsSection
    readonly property bool agentSelected: app.selectedAgentId !== ""
    readonly property bool terminalSelected: app.shells.selected !== ""
    /// A page of the sections: no agent and no terminal is open.
    readonly property bool pageShown: !agentSelected && !terminalSelected
    readonly property bool connected: app.connectionState === "connected"

    // Leaving the global files with unsaved edits asks first; every other move goes straight through.
    function leave(step, toTerminal) {
        // Whatever page or agent opens, a terminal is not on screen any more.
        const go = function() { if (!toTerminal) app.shells.deselect(); step() }
        if (view.section === "skills" && view.pageShown && skills.tab === "files") unsaved.run(go); else go()
    }
    function openTerminal(id) { leave(function() { app.selectAgent(""); app.shells.select(id) }, true) }
    /// "+": the row is made only once the screen may be left, as for every other way of leaving it.
    function newTerminal(folder) { leave(function() { app.selectAgent(""); app.shells.select(app.shells.add(folder || "")) }, true) }
    function openSettings(name) { leave(function() { if (name) app.settingsSection = name; app.selectAgent(""); app.section = "settings" }) }
    function openQuestions() { leave(function() { app.selectAgent(""); app.section = "questions" }) }
    function openInbox() { leave(function() { app.selectAgent(""); app.section = "inbox" }) }
    function openRoutines() { leave(function() { app.selectAgent(""); app.section = "routines" }) }
    function openBoards() { leave(function() { app.selectAgent(""); app.section = "boards" }) }
    function openPlan() { leave(function() { app.selectAgent(""); app.section = "plan" }) }
    function openTimeline() { leave(function() { app.selectAgent(""); app.section = "timeline" }) }
    function openLogs() { leave(function() { app.selectAgent(""); app.section = "logs" }) }
    function readLog(path, host) { leave(function() { app.selectAgent(""); app.section = "logs"; app.logReader.open(path, host) }) }
    Connections { target: app; function onReadRequested(path, host) { view.readLog(path, host) } }
    function openSkills() { leave(function() { app.selectAgent(""); app.section = "skills" }) }
    function openUsage() { leave(function() { app.selectAgent(""); app.section = "usage" }) }
    function openTeach(project) { leave(function() { app.selectAgent(""); app.section = "teach"; app.teach.open(project) }) }
    function openBranches() { leave(function() { app.selectAgent(""); app.section = "branches" }) }
    function openSearch() { leave(function() { app.selectAgent(""); app.section = "search" }) }
    function openMachine() { leave(function() { app.selectAgent(""); app.section = "machine" }) }
    function openAgentPage(id) { leave(function() { app.selectAgent(id) }) }
    function closeSheets() { agentSheet.close(); skills.closeDialogs() }
    function newAgent(item) { agentSheet.sourceItem = item || null; agentSheet.open() }

    Shortcut { sequence: "Ctrl+N"; onActivated: view.newAgent(null) }
    Shortcut { sequence: "Ctrl+F"; onActivated: sidebar.focusSearch() }

    CollisionsPanel {}
    CollisionDiff {}

    UpdateBanner {
        id: updateBanner
        anchors { top: parent.top; left: parent.left; right: parent.right }
        z: 3
    }

    ErrorBar {
        id: errorBar
        anchors { top: updateBanner.bottom; left: parent.left; right: parent.right }
        z: 3
    }

    // Said once: OpenCode's own rules allow nearly every tool.
    ClosableMessage {
        id: openCodeNotice
        objectName: "openCodeNotice"
        anchors { top: errorBar.bottom; left: parent.left; right: parent.right }
        z: 3
        visible: app.openCodeNotice
        type: Kirigami.MessageType.Information
        text: "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise."
        onDismissed: app.dismissOpenCodeNotice()
    }

    RowLayout {
        anchors { top: openCodeNotice.visible ? openCodeNotice.bottom : errorBar.bottom; left: parent.left; right: parent.right; bottom: parent.bottom }
        spacing: 0

        Sidebar {
            id: sidebar
            // The terminal needs most of the window: on a small window the sidebar gives way.
            readonly property real least: Look.size(216)
            readonly property real most: Math.max(least, Math.min(Look.size(480), view.width * 0.27))
            Layout.preferredWidth: Math.round(Math.max(least, Math.min(most, app.sidebarWidth > 0 ? app.sidebarWidth : Look.size(288))))
            Layout.fillHeight: true
            section: view.section
            onInboxRequested: view.openInbox()
            onQuestionsRequested: view.openQuestions()
            onBranchesRequested: view.openBranches()
            onSkillsRequested: view.openSkills()
            onTeachRequested: (project) => view.openTeach(project)
            onUsageRequested: view.openUsage()
            onMachineRequested: view.openMachine()
            onLeftRunningRequested: { view.openMachine(); machine.toTop() }
            onSearchRequested: view.openSearch()
            onBoardsRequested: view.openBoards()
            onPlanRequested: view.openPlan()
            onRoutinesRequested: view.openRoutines()
            onTimelineRequested: view.openTimeline()
            onLogsRequested: view.openLogs()
            onAgentRequested: (id) => view.openAgentPage(id)
            onTerminalRequested: (id) => view.openTerminal(id)
            onTerminalNewRequested: view.newTerminal()
            onTerminalRenameRequested: (id) => shellDialogs.rename(id)
            onTerminalCloseRequested: (id) => shellDialogs.close(id)
            onTerminalInFolderRequested: shellDialogs.inFolder()
            onSettingsRequested: (name) => view.openSettings(name)
            onNewAgentRequested: view.newAgent(null)
        }
        // Drag the divider to resize the sidebar; the width is remembered. A line to see, wider to grab: most of it lies
        // over the sidebar, because the terminal widget on the other side takes its own clicks.
        Rectangle {
            Layout.fillHeight: true
            Layout.preferredWidth: 1
            color: Look.line
            z: 2
            MouseArea {
                objectName: "sidebarHandle"
                anchors { top: parent.top; bottom: parent.bottom }
                x: -8
                width: 12
                cursorShape: Qt.SplitHCursor
                preventStealing: true
                property real startX: 0
                property real startWidth: 0
                onPressed: (mouse) => { startX = mapToItem(view, mouse.x, 0).x; startWidth = sidebar.width }
                onPositionChanged: (mouse) => {
                    if (!pressed) return
                    const dx = mapToItem(view, mouse.x, 0).x - startX
                    app.sidebarWidth = Math.round(Math.max(sidebar.least, Math.min(sidebar.most, startWidth + dx)))
                }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            // Core is not reachable: nothing else can work, so say so and offer to start it.
            DisconnectedPane { anchors.fill: parent; visible: !view.connected; z: 2 }

            QuestionsPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "questions"
                onOpenAgent: (id) => view.openAgentPage(id)
            }
            BranchesPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "branches"
                onOpenAgent: (id) => view.openAgentPage(id)
            }
            SearchPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "search"
                onOpenAgent: (id) => view.openAgentPage(id)
            }
            InboxPage {
                id: inboxPage
                onStartSeveral: (items) => startSheet.start(items)
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "inbox"
                onSendToAgent: (item) => view.newAgent(item)
                onOpenSettings: (name) => view.openSettings(name)
            }
            UsagePage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "usage"
            }
            RoutinesPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "routines"
                onOpenAgent: (id) => view.openAgentPage(id)
            }
            BoardsPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "boards"
                onOpenAgent: (id) => view.openAgentPage(id)
            }
            PlanPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "plan"
            }
            TimelinePage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "timeline"
            }
            LogReaderPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "logs"
            }
            TeachPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "teach"
            }
            MachinePage {
                id: machine
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "machine"
            }
            SkillsPage {
                id: skills
                anchors.fill: parent
                guard: unsaved
                visible: view.connected && view.pageShown && view.section === "skills"
            }
            SettingsPage {
                anchors.fill: parent
                visible: view.connected && view.pageShown && view.section === "settings"
                section: view.settingsSection
                onSectionChanged: app.settingsSection = section
            }
            // A shell needs no Core, so it stays when Core is gone.
            TerminalPage {
                id: terminalPage
                anchors.fill: parent
                // Without Core the page that says so is shown instead; the shell goes on, hidden, and is there when Core is back.
                visible: view.terminalSelected && view.connected
                onRenameRequested: (id) => shellDialogs.rename(id)
                onCloseRequested: (id) => shellDialogs.close(id)
            }
            AgentPage {
                id: agentPage
                anchors.fill: parent
                visible: view.connected && view.agentSelected
                agent: app.selectedAgent
                onLinkRequested: linkDialog.open()
                onOpenSettings: (name) => view.openSettings(name)
            }
        }
    }

    JumpField {
        id: jumpField
        objectName: "jumpField"
        onChosen: (entry) => view.jumpTo(entry)
    }
    Connections { target: app; function onJumpRequested() { jumpField.open() } }
    function jumpTo(entry) {
        if (entry.kind === "agent") openAgentPage(entry.id)
        else if (entry.kind === "item") { openInbox(); inboxPage.reveal(entry.id) }
        else if (entry.kind === "new") { newAgent(null); if (entry.id) agentSheet.task = entry.id }
        else if (entry.kind === "template") { newAgent(null); agentSheet.useTemplate(entry.id) }
        else if (entry.kind === "yes") app.answerYes(entry.id)
        else if (entry.kind === "questions") openQuestions()
        else if (entry.kind === "search") openSearch()
        else if (entry.kind === "branches") openBranches()
        else if (entry.kind === "boards") openBoards()
        else if (entry.kind === "plan") openPlan()
        else if (entry.kind === "routines") openRoutines()
        else if (entry.kind === "timeline") openTimeline()
        else if (entry.kind === "logs") openLogs()
        else if (entry.kind === "teach") openTeach(entry.id)
        else if (entry.kind === "refresh") app.refreshInbox()
        else if (entry.kind === "update") app.checkForUpdates()
        else if (entry.kind === "settings") openSettings(entry.id)
        else if (entry.kind === "disk") openSettings("disk")
        else if (entry.kind === "finish") { openAgentPage(entry.id); Qt.callLater(() => agentPage.finish()) }
    }

    StartSheet { id: startSheet }
    TerminalDialogs { id: shellDialogs; onChosen: (folder) => view.newTerminal(folder) }
    TemplateDialog { id: templateDialog }
    Connections { target: app.templates; function onProposed(values) { templateDialog.propose(values) } }

    AgentSheet {
        id: agentSheet
        onSaveAsTemplate: (values) => templateDialog.propose(values)
        onCreated: (id) => app.section = "inbox"
    }
    LinkTicketDialog { id: linkDialog }
    Binding { target: linkDialog; property: "agent"; value: app.selectedAgent; when: !linkDialog.visible; restoreMode: Binding.RestoreNone }
    UnsavedGuard { id: unsaved }
    QuitDialog { id: quitDialog }
    Connections { target: app; function onQuitAsked(names, reason) { quitDialog.ask(names, reason) } }

    // Opening an agent from a notification or the tray leaves the inbox behind.
    Connections {
        target: app
        function onSelectedAgentChanged() { if (app.selectedAgentId !== "") app.section = "inbox" }
    }
}
