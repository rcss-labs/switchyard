import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Switchyard.Native

/// The agent's own CLI in a Konsole part. The widget is placed over TerminalSlot by the main window.
Item {
    id: tab
    property var agent: ({})
    /// How much of this area, from the right, a panel covers.
    property real covered: 0
    /// The same from the top: the dropdown of the orange bar.
    property real coveredTop: 0
    /// A card moves aside for the panel, unless what would be left is too narrow to read. The terminal never moves.
    readonly property real inset: width - covered >= Kirigami.Units.gridUnit * 11 ? covered : 0
    /// Done, failed or in review: the agent has nothing left to run.
    readonly property bool finished: ["done", "failed", "review"].indexOf(tab.agent.state) >= 0

    Rectangle { anchors.fill: parent; color: Brand.carbon }

    // "Starting..." while the launch is on its way; after 10 s without one, it is queued behind other agents.
    property bool waitedLong: false
    readonly property bool waiting: terminals.mode === "waiting"
    onWaitingChanged: waitedLong = false
    Timer { interval: 10000; running: tab.waiting; onTriggered: tab.waitedLong = true }

    TerminalSlot {
        id: slot
        anchors.fill: parent
        // The last screen is shown below the note, and the note about files above both.
        anchors.topMargin: (endedBar.visible ? endedBar.height : 0) + (filesBar.visible ? filesBar.height : 0)
        active: Brand.overlayCount === 0
        coveredWidth: tab.covered
        coveredHeight: Math.max(0, tab.coveredTop - anchors.topMargin)
    }

    // Files dropped or pasted on the terminal: while they are copied, and why nothing was pasted.
    Rectangle {
        id: filesBar
        objectName: "filesBar"
        readonly property bool busy: app.attachments.revision >= 0 && app.attachments.busy(tab.agent.id || "")
        readonly property string problem: app.attachments.revision >= 0 ? app.attachments.problem(tab.agent.id || "") : ""
        visible: busy || problem !== ""
        anchors { left: parent.left; right: parent.right; top: parent.top }
        height: visible ? Math.max(Kirigami.Units.gridUnit * 2.4, filesText.implicitHeight + Kirigami.Units.largeSpacing) : 0
        color: Kirigami.Theme.neutralBackgroundColor
        RowLayout {
            anchors.fill: parent
            anchors.margins: Kirigami.Units.smallSpacing
            anchors.rightMargin: Kirigami.Units.smallSpacing + tab.inset
            QQC2.BusyIndicator { visible: filesBar.busy; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
            QQC2.Label {
                id: filesText
                objectName: "filesText"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: filesBar.problem !== "" ? filesBar.problem : "Copying the files\u2026"
            }
            QQC2.ToolButton {
                objectName: "filesDismiss"
                visible: filesBar.problem !== ""
                icon.name: "dialog-close"
                display: QQC2.AbstractButton.IconOnly
                text: "Close"
                onClicked: app.attachments.dismiss(tab.agent.id)
            }
        }
    }

    // A thin row, not an overlay on the terminal, when the program in the terminal has ended.
    Rectangle {
        id: endedBar
        objectName: "endedBar"
        visible: terminals.exited
        anchors { left: parent.left; right: parent.right; top: filesBar.visible ? filesBar.bottom : parent.top }
        height: Kirigami.Units.gridUnit * 2.4
        color: Kirigami.Theme.neutralBackgroundColor
        RowLayout {
            anchors.fill: parent
            anchors.margins: Kirigami.Units.smallSpacing
            anchors.rightMargin: Kirigami.Units.smallSpacing + tab.inset
            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere" ? "This agent was taken over in another window."
                    : "The agent's terminal ended."
            }
            QQC2.Button {
                visible: tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere"
                text: "Bring it here"
                icon.name: "view-restore"
                onClicked: terminals.bringHere()
            }
            QQC2.Button {
                objectName: "reopenButton"
                // Not for an agent that is finished: there is nothing to run again. Core offers a run when one is wanted.
                visible: !(tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere") && !tab.finished
                text: "Open again"
                icon.name: "view-refresh"
                onClicked: terminals.reattach()
            }
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        anchors.horizontalCenterOffset: -tab.inset / 2
        width: Math.min(parent.width - tab.inset - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 32)
        visible: !terminals.ready && !terminals.exited
        spacing: Kirigami.Units.largeSpacing

        QQC2.BusyIndicator {
            readonly property bool spin: terminals.error === "" && terminals.unavailableReason === "" && (terminals.mode === "" || (terminals.mode === "waiting" && !tab.waitedLong))
            Layout.alignment: Qt.AlignHCenter
            running: spin
            visible: spin
        }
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
            text: tab.waitedLong ? "Waiting to start. Other agents are starting first." : "Starting\u2026"
        }
        QQC2.Label {
            objectName: "coreTooOld"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "oldcore"
            color: "white"
            text: "This Switchyard Core is too old to run agents in this app. Update Switchyard, then open the app again."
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
            text: tab.agent.waitingReason === "interrupted" ? "This agent was stopped while it was working. A step may be half done." : tab.agent.unusedForDays ? "Not used for 3 days." : "This agent has no terminal."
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
            text: "This agent is open in another window."
        }
        QQC2.Button {
            objectName: "startButton"
            Layout.alignment: Qt.AlignHCenter
            visible: terminals.mode === "idle" && terminals.error === "" && tab.agent.waitingReason !== "interrupted" && tab.agent.unusedForDays === true // only an agent that was left alone for days is started from here
            text: "Start"
            icon.name: "media-playback-start"
            onClicked: terminals.reattach()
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
            text: tab.agent.state === "preparing" ? "Preparing the workspace. The terminal appears when the agent starts." : "Starting\u2026"
        }
    }
}
