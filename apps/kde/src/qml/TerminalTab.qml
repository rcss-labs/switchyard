import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Switchyard.Native

/// The agent's own CLI in a Konsole part. The widget is placed over TerminalSlot by the main window.
Item {
    id: tab
    property var agent: ({})
    property bool active: false

    Rectangle { anchors.fill: parent; color: Brand.carbon }

    TerminalSlot {
        id: slot
        anchors.fill: parent
        active: tab.active && Brand.overlayCount === 0
    }

    // A thin row, not an overlay on the terminal, when the program in the terminal has ended.
    Rectangle {
        id: endedBar
        objectName: "endedBar"
        visible: terminals.exited
        anchors { left: parent.left; right: parent.right; top: parent.top }
        height: Kirigami.Units.gridUnit * 2.4
        color: Kirigami.Theme.neutralBackgroundColor
        RowLayout {
            anchors.fill: parent
            anchors.margins: Kirigami.Units.smallSpacing
            QQC2.Label { Layout.fillWidth: true; text: "The terminal session ended (for example you detached from tmux). The agent itself keeps running."; elide: Text.ElideRight }
            QQC2.Button { text: "Reattach"; icon.name: "view-refresh"; onClicked: terminals.reattach() }
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 32)
        visible: !terminals.ready && !terminals.exited
        spacing: Kirigami.Units.largeSpacing

        QQC2.BusyIndicator { Layout.alignment: Qt.AlignHCenter; running: visible && terminals.error === "" && terminals.unavailableReason === ""; visible: running }
        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            visible: terminals.unavailableReason !== "" || terminals.error !== ""
            icon.name: "dialog-error"
            text: app.plainText(terminals.unavailableReason !== "" ? "Terminal not available" : "Could not attach to the agent")
            explanation: app.plainText(terminals.unavailableReason !== "" ? terminals.unavailableReason : terminals.error)
            helpfulAction: terminals.unavailableReason === "" ? retryAction : null
            Kirigami.Action { id: retryAction; text: "Try again"; icon.name: "view-refresh"; onTriggered: terminals.retry() }
        }
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.alignment: Qt.AlignHCenter
            visible: terminals.error === "" && terminals.unavailableReason === ""
            color: "white"
            text: tab.agent.state === "preparing" ? "Preparing the workspace. The terminal appears when the agent starts." : "Attaching to the agent..."
        }
    }
}
