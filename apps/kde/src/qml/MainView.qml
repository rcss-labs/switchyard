import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Sidebar + focus pane (design 12.1).
Item {
    id: view
    objectName: "mainView"
    /// "inbox" or "settings" when no agent is selected.
    property string section: "inbox"
    property string settingsSection: "general"
    readonly property bool agentSelected: app.selectedAgentId !== ""
    readonly property bool connected: app.connectionState === "connected"

    function openSettings(name) { settingsSection = name || settingsSection; app.selectAgent(""); section = "settings" }
    function openInbox() { app.selectAgent(""); section = "inbox" }
    function closeSheets() { agentSheet.close() }
    function newAgent(item) { agentSheet.sourceItem = item || null; agentSheet.open() }

    Shortcut { sequence: "Ctrl+N"; onActivated: view.newAgent(null) }
    Shortcut { sequence: "Ctrl+F"; onActivated: sidebar.focusSearch() }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        Sidebar {
            id: sidebar
            Layout.preferredWidth: Kirigami.Units.gridUnit * 16
            Layout.fillHeight: true
            section: view.section
            onInboxRequested: view.openInbox()
            onSettingsRequested: (name) => view.openSettings(name)
            onNewAgentRequested: view.newAgent(null)
        }
        Kirigami.Separator { Layout.fillHeight: true }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            // Core is not reachable: nothing else can work, so say so and offer to start it.
            DisconnectedPane { anchors.fill: parent; visible: !view.connected; z: 2 }

            InboxPage {
                anchors.fill: parent
                visible: view.connected && !view.agentSelected && view.section === "inbox"
                onSendToAgent: (item) => view.newAgent(item)
                onOpenSettings: (name) => view.openSettings(name)
            }
            SettingsPage {
                anchors.fill: parent
                visible: view.connected && !view.agentSelected && view.section === "settings"
                section: view.settingsSection
                onSectionChanged: view.settingsSection = section
            }
            AgentPage {
                anchors.fill: parent
                visible: view.connected && view.agentSelected
                agent: app.selectedAgent
                onLinkRequested: linkDialog.open()
            }
        }
    }

    AgentSheet {
        id: agentSheet
        onCreated: (id) => view.section = "inbox"
    }
    LinkTicketDialog { id: linkDialog; agent: app.selectedAgent }

    // Opening an agent from a notification or the tray lands on its tab.
    Connections {
        target: app
        function onSelectedAgentChanged() { if (app.selectedAgentId !== "") view.section = "inbox" }
    }
}
