import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Rectangle {
    id: sidebar
    property string section: "inbox"
    signal inboxRequested()
    signal skillsRequested()
    signal usageRequested()
    signal machineRequested()
    signal agentRequested(string id)
    signal settingsRequested(string name)
    signal newAgentRequested()
    function focusSearch() { search.forceActiveFocus() }

    color: Kirigami.Theme.alternateBackgroundColor
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false

    // Asked once; the dialog says the files stay. Delete on a finished agent and the menus below both come here.
    function askRemove(ids) { if (ids.length > 0) removeDialog.ask(ids) }
    RemoveDialog { id: removeDialog }

    readonly property var groupOrder: ["Waiting on me", "Running", "Review", "Done"]

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing

        PrimaryButton {
            Layout.fillWidth: true
            text: "New agent"
            icon.name: "list-add"
            onClicked: sidebar.newAgentRequested()
            Accessible.description: "Start an agent with no ticket behind it (Ctrl+N)"
        }
        Kirigami.SearchField {
            id: search
            Layout.fillWidth: true
            placeholderText: "Search agents"
            Component.onCompleted: text = app.agentSearch
            onTextChanged: app.setAgentSearch(text)
        }

        QQC2.ItemDelegate {
            id: inboxRow
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "inbox" && app.selectedAgentId === ""
            onClicked: sidebar.inboxRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "mail-folder-inbox"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Inbox"; Layout.fillWidth: true; font.bold: app.inboxUnseen > 0 }
                Badge { visible: app.inboxUnseen > 0; text: app.inboxUnseen }
            }
        }

        Kirigami.Heading {
            level: 5
            text: "AI agents"
            opacity: 0.7
            Layout.leftMargin: Kirigami.Units.smallSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
        }

        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: app.agents
            currentIndex: -1
            reuseItems: false
            section.property: "group"
            section.delegate: RowLayout {
                width: ListView.view ? ListView.view.width : 0
                height: Kirigami.Units.gridUnit * 1.6
                // The Done group: right click offers to remove every finished agent shown.
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    enabled: section === "Done" && app.removeSupported
                    onTapped: groupMenu.popup()
                }
                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.leftMargin: Kirigami.Units.smallSpacing
                    text: section + " (" + (app.groupCounts[section] || 0) + ")"
                    font: { const f = Kirigami.Theme.smallFont; f.bold = true; return f }
                    color: section === "Waiting on me" ? (Kirigami.Theme.backgroundColor.hslLightness < 0.5 ? Brand.signalOrange : Brand.orangeText)
                         : section === "Failed" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
                }
            }
            QQC2.Menu {
                id: groupMenu
                QQC2.MenuItem {
                    objectName: "removeAllFinished"
                    text: "Remove all finished"
                    icon.name: "list-remove"
                    enabled: app.finishedAgentIds().length > 0
                    onTriggered: sidebar.askRemove(app.finishedAgentIds())
                }
            }
            delegate: QQC2.ItemDelegate {
                id: row
                font: Kirigami.Theme.defaultFont
                required property string agentId
                required property string name
                required property string agent
                required property string host
                required property string branch
                required property string state
                required property string stateLabel
                required property string waitingReason
                width: ListView.view.width
                highlighted: app.selectedAgentId === agentId
                onClicked: { forceActiveFocus(); sidebar.agentRequested(agentId) }
                Accessible.name: name + ", " + stateLabel
                Keys.onDeletePressed: if (app.canRemove(agentId)) sidebar.askRemove([agentId])
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    enabled: app.canRemove(row.agentId)
                    onTapped: rowMenu.popup()
                }
                QQC2.Menu {
                    id: rowMenu
                    QQC2.MenuItem {
                        objectName: "removeFromList"
                        text: "Remove from list"
                        icon.name: "list-remove"
                        onTriggered: sidebar.askRemove([row.agentId])
                    }
                }
                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing
                    Rectangle {
                        implicitWidth: Kirigami.Units.gridUnit * 0.6
                        implicitHeight: implicitWidth
                        radius: width / 2
                        color: row.state === "waiting_on_me" ? Brand.signalOrange
                             : row.state === "failed" ? Kirigami.Theme.negativeTextColor
                             : row.state === "running" || row.state === "planning" || row.state === "preparing" ? Kirigami.Theme.positiveTextColor
                             : row.state === "review" ? Brand.infoBlue : Kirigami.Theme.disabledTextColor
                    }
                    ColumnLayout {
                        spacing: 0
                        Layout.fillWidth: true
                        QQC2.Label { textFormat: Text.PlainText; text: row.name; elide: Text.ElideRight; Layout.fillWidth: true; font.bold: row.state === "waiting_on_me" }
                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            opacity: 0.7
                            font: Kirigami.Theme.smallFont
                            text: (row.agent === "codex" ? "Codex" : "Claude")
                                + (row.host !== "local" ? " @ " + row.host : "")
                                + (row.state === "failed" ? " - Failed" : row.state === "preparing" ? " - Preparing" : row.state === "planning" ? " - Planning" : "")
                                + (row.waitingReason === "plan_ready" ? " - Plan ready" : row.waitingReason === "approval" ? " - Approval needed" : row.waitingReason === "question" ? " - Has a question" : row.waitingReason === "credentials_unavailable" ? " - Credentials unavailable" : row.waitingReason === "interrupted" ? " - Stopped in the middle of its work" : row.waitingReason === "terminal" ? " - Asking in the terminal" : "")
                        }
                    }
                }
            }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.largeSpacing * 2
                visible: list.count === 0
                text: app.plainText(app.agentCount === 0 ? "No agents yet" : "No matching agents")
                explanation: app.plainText(app.agentCount === 0 ? "Choose New agent, or send an inbox item to an agent." : "Nothing matches the search.")
            }
        }

        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.ItemDelegate {
            objectName: "usageRow"
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "usage" && app.selectedAgentId === ""
            onClicked: sidebar.usageRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "office-chart-bar"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Usage"; Layout.fillWidth: true }
            }
        }
        QQC2.ItemDelegate {
            objectName: "machineRow"
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "machine" && app.selectedAgentId === ""
            onClicked: sidebar.machineRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "utilities-system-monitor"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Machine"; Layout.fillWidth: true }
            }
        }
        QQC2.ItemDelegate {
            objectName: "skillsRow"
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "skills" && app.selectedAgentId === ""
            onClicked: sidebar.skillsRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "plugins"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Skills & Plugins"; Layout.fillWidth: true; elide: Text.ElideRight }
            }
        }
        QQC2.ItemDelegate {
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "settings" && app.selectedAgentId === "" && app.settingsSection === "hosts"
            onClicked: sidebar.settingsRequested("hosts")
            contentItem: RowLayout {
                Kirigami.Icon { source: "network-server"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Hosts"; Layout.fillWidth: true }
                QQC2.Label { textFormat: Text.PlainText; text: app.hostCount; opacity: 0.7 }
            }
        }
        QQC2.ItemDelegate {
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: (sidebar.section === "settings" && app.selectedAgentId === "") && app.settingsSection !== "hosts"
            onClicked: sidebar.settingsRequested("")
            contentItem: RowLayout {
                Kirigami.Icon { source: "configure"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Settings"; Layout.fillWidth: true }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            Rectangle {
                implicitWidth: Kirigami.Units.gridUnit * 0.6; implicitHeight: implicitWidth; radius: width / 2
                color: app.connectionState === "connected" ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.negativeTextColor
            }
            QQC2.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                text: app.connectionState === "connected" ? "Core " + app.coreVersion : app.connectionState === "connecting" ? "Connecting to Core..." : "Core not connected"
            }
        }
    }
}
