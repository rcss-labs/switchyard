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
            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: !app.directTerminal ? "The terminal session ended (for example you detached from tmux). The agent itself keeps running."
                    : tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere" ? "This agent was taken over in another window."
                    : "The agent's terminal ended."
            }
            QQC2.Button {
                visible: app.directTerminal && (tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere")
                text: "Bring it here"
                icon.name: "view-restore"
                onClicked: terminals.bringHere()
            }
            QQC2.Button {
                visible: !app.directTerminal || !(tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere")
                text: app.directTerminal ? "Open again" : "Reattach"
                icon.name: "view-refresh"
                onClicked: terminals.reattach()
            }
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 32)
        visible: !terminals.ready && !terminals.exited
        spacing: Kirigami.Units.largeSpacing

        QQC2.BusyIndicator { Layout.alignment: Qt.AlignHCenter; running: visible && terminals.error === "" && terminals.unavailableReason === "" && (terminals.mode === "" || terminals.mode === "waiting"); visible: running }
        // Direct terminal: why there is no terminal here. The run itself is started by Core's offer, not by looking at it.
        QQC2.Label {
            objectName: "terminalWaiting"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "waiting" && terminals.error === ""
            color: "white"
            text: "Waiting to start. The terminal opens as soon as Switchyard has made it."
        }
        QQC2.Label {
            objectName: "terminalIdle"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "idle" && terminals.error === ""
            color: "white"
            text: "This agent is not running in a terminal right now."
        }
        QQC2.Label {
            objectName: "terminalElsewhere"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "elsewhere" && terminals.error === ""
            color: "white"
            text: "Open in another window. This agent runs in a terminal outside this one (another Switchyard window, or yard in your own terminal). It is shown in one place at a time."
        }
        QQC2.Button {
            objectName: "bringHereButton"
            Layout.alignment: Qt.AlignHCenter
            visible: terminals.mode === "elsewhere" && terminals.error === ""
            text: "Bring it here"
            icon.name: "view-restore"
            onClicked: terminals.bringHere()
        }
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
            visible: terminals.error === "" && terminals.unavailableReason === "" && terminals.mode === ""
            color: "white"
            text: tab.agent.state === "preparing" ? "Preparing the workspace. The terminal appears when the agent starts." : "Attaching to the agent..."
        }
    }
}
