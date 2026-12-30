import QtQuick
import QtQuick.Layouts

Rectangle {
    id: sidebar
    objectName: "sidebar"
    property string section: "inbox"
    signal inboxRequested()
    signal questionsRequested()
    signal branchesRequested()
    signal skillsRequested()
    signal usageRequested()
    signal machineRequested()
    signal leftRunningRequested()
    signal searchRequested()
    signal boardsRequested()
    signal planRequested()
    signal routinesRequested()
    signal timelineRequested()
    signal logsRequested()
    signal teachRequested(string project)
    signal agentRequested(string id)
    signal terminalRequested(string id)
    signal terminalNewRequested()
    signal terminalRenameRequested(string id)
    signal terminalCloseRequested(string id)
    signal terminalInFolderRequested()
    signal settingsRequested(string name)
    signal newAgentRequested()
    function focusSearch() { nav.focusSearch() }

    color: Look.side

    // Asked once; the dialog says the files stay. Delete on a finished agent and the menus of the list both come here.
    function askRemove(ids) { if (ids.length > 0) removeDialog.ask(ids) }
    RemoveDialog { id: removeDialog }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: Look.m
        spacing: Look.s

        SidebarNav {
            id: nav
            Layout.fillWidth: true
            section: sidebar.section
            onNewAgentRequested: sidebar.newAgentRequested()
            onInboxRequested: sidebar.inboxRequested()
            onQuestionsRequested: sidebar.questionsRequested()
            onBoardsRequested: sidebar.boardsRequested()
            onPlanRequested: sidebar.planRequested()
            onRoutinesRequested: sidebar.routinesRequested()
        }
        AgentList {
            id: agents
            Layout.fillWidth: true
            Layout.fillHeight: true
            // The agents are what the sidebar is for.
            Layout.minimumHeight: Math.ceil(sidebar.height * 0.4)
            onAgentRequested: (id) => sidebar.agentRequested(id)
            onTeachRequested: (project) => sidebar.teachRequested(project)
            onLeftRunningRequested: sidebar.leftRunningRequested()
            onRemoveRequested: (ids) => sidebar.askRemove(ids)
        }
        TerminalList {
            id: shells
            Layout.fillWidth: true
            // Close under the agents, and no wider than it must be: a low window needs the room for the agents.
            Layout.topMargin: -Look.xs
            Layout.bottomMargin: -Look.xs
            onOpenRequested: (id) => sidebar.terminalRequested(id)
            onNewRequested: sidebar.terminalNewRequested()
            onRenameRequested: (id) => sidebar.terminalRenameRequested(id)
            onCloseRequested: (id) => sidebar.terminalCloseRequested(id)
            onInFolderRequested: sidebar.terminalInFolderRequested()
        }
        SidebarTools {
            Layout.fillWidth: true
            Layout.fillHeight: false
            Layout.preferredHeight: Math.min(implicitHeight, Math.max(0, column.height - nav.implicitHeight - agents.Layout.minimumHeight - (shells.visible ? shells.implicitHeight + column.spacing - Look.xs * 2 : 0) - column.spacing * 2))
            section: sidebar.section
            onBranchesRequested: sidebar.branchesRequested()
            onSkillsRequested: sidebar.skillsRequested()
            onUsageRequested: sidebar.usageRequested()
            onMachineRequested: sidebar.machineRequested()
            onSearchRequested: sidebar.searchRequested()
            onTimelineRequested: sidebar.timelineRequested()
            onLogsRequested: sidebar.logsRequested()
            onSettingsRequested: sidebar.settingsRequested("")
        }
    }
}
