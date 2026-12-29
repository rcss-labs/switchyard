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
    readonly property real inset: width - covered >= Look.size(200) ? covered : 0
    /// Done, failed or in review: the agent has nothing left to run.
    readonly property bool finished: ["done", "failed", "review"].indexOf(tab.agent.state) >= 0

    Rectangle { anchors.fill: parent; color: Brand.carbon }
    /// The ground is black in both schemes.
    readonly property color onBlack: "#F3F2EF"
    readonly property color onBlackQuiet: "#C9C7C0"

    // "Starting..." while the launch is on its way; after 10 s without one, it is queued behind other agents.
    property bool waitedLong: false
    readonly property bool waiting: terminals.mode === "waiting"
    onWaitingChanged: waitedLong = false
    Timer { interval: 10000; running: tab.waiting; onTriggered: tab.waitedLong = true }

    TerminalSlot {
        id: slot
        anchors.fill: parent
        // The last screen is shown below the note, and the note about files above both.
        // By what shows them, not by `visible`: a hidden tab keeps its size.
        anchors.topMargin: (terminals.exited ? endedBar.height : 0) + (filesBar.busy || filesBar.problem !== "" ? filesBar.height : 0)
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
        height: busy || problem !== "" ? Math.max(Look.size(48), filesText.implicitHeight + Look.l) : 0
        color: Qt.tint(Look.page, Look.toneWash("attention"))
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Look.l
            anchors.rightMargin: Look.m + tab.inset
            spacing: Look.s
            QQC2.BusyIndicator { visible: filesBar.busy; running: visible; implicitWidth: Look.size(22); implicitHeight: implicitWidth }
            Words {
                id: filesText
                objectName: "filesText"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: filesBar.problem !== "" ? filesBar.problem : "Copying the files\u2026"
            }
            ActionButton {
                objectName: "filesDismiss"
                kind: "ghost"
                visible: filesBar.problem !== ""
                icon.name: "dialog-close"
                tip: "Close"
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
        height: Look.size(48)
        color: Qt.tint(Look.page, Look.toneWash("attention"))
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Look.l
            anchors.rightMargin: Look.m + tab.inset
            spacing: Look.s
            Words {
                Layout.fillWidth: true
                text: tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere" ? "This agent was taken over in another window."
                    : "The agent's terminal ended."
            }
            ActionButton {
                visible: tab.agent.terminal === "live" || tab.agent.terminal === "elsewhere"
                text: "Bring it here"
                icon.name: "view-restore"
                onClicked: terminals.bringHere()
            }
            ActionButton {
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
        width: Math.min(parent.width - tab.inset - Look.xl * 2, Look.size(560))
        visible: !terminals.ready && !terminals.exited
        spacing: Look.l

        QQC2.BusyIndicator {
            readonly property bool spin: terminals.error === "" && terminals.unavailableReason === "" && (terminals.mode === "" || (terminals.mode === "waiting" && !tab.waitedLong))
            Layout.alignment: Qt.AlignHCenter
            running: spin
            visible: spin
        }
        // Direct terminal: why there is no terminal here. The run itself is started by Core's offer, not by looking at it.
        Words {
            objectName: "terminalWaiting"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "waiting" && terminals.error === ""
            color: tab.onBlack
            text: tab.waitedLong ? "Waiting to start. Other agents are starting first." : "Starting\u2026"
        }
        Words {
            objectName: "coreTooOld"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "oldcore"
            color: tab.onBlack
            text: "This Switchyard Core is too old to run agents in this app. Update Switchyard, then open the app again."
        }
        Words {
            objectName: "terminalIdle"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "idle" && terminals.error === ""
            color: tab.onBlack
            text: tab.agent.waitingReason === "interrupted" ? "This agent was stopped while it was working. A step may be half done." : tab.agent.unusedForDays ? "Not used for 3 days." : "This agent has no terminal."
        }
        Words {
            objectName: "terminalElsewhere"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            visible: terminals.mode === "elsewhere" && terminals.error === ""
            color: tab.onBlack
            text: "This agent is open in another window."
        }
        ActionButton {
            objectName: "startButton"
            Layout.alignment: Qt.AlignHCenter
            visible: terminals.mode === "idle" && terminals.error === "" && tab.agent.waitingReason !== "interrupted" && tab.agent.unusedForDays === true // only an agent that was left alone for days is started from here
            text: "Start"
            icon.name: "media-playback-start"
            onClicked: terminals.reattach()
        }
        ActionButton {
            objectName: "bringHereButton"
            Layout.alignment: Qt.AlignHCenter
            visible: terminals.mode === "elsewhere" && terminals.error === ""
            text: "Bring it here"
            icon.name: "view-restore"
            onClicked: terminals.bringHere()
        }
        // Why there is no terminal. Drawn here: a theme's dark words are lost on this black.
        ColumnLayout {
            id: trouble
            readonly property bool unavailable: terminals.unavailableReason !== ""
            visible: unavailable || terminals.error !== ""
            Layout.fillWidth: true
            spacing: Look.m
            Glyph { source: "dialog-error"; size: 32; color: tab.onBlackQuiet; Layout.alignment: Qt.AlignHCenter }
            Words {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                color: tab.onBlack
                font.pixelSize: Look.size(17)
                font.weight: Font.DemiBold
                text: trouble.unavailable ? "Terminal not available" : "Could not attach to the agent"
            }
            Words {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                color: tab.onBlackQuiet
                text: trouble.unavailable ? terminals.unavailableReason : terminals.error
            }
            ActionButton {
                Layout.alignment: Qt.AlignHCenter
                visible: !trouble.unavailable
                text: "Try again"
                icon.name: "view-refresh"
                onClicked: terminals.retry()
            }
        }
        Words {
            Layout.alignment: Qt.AlignHCenter
            visible: terminals.error === "" && terminals.unavailableReason === "" && terminals.mode === ""
            color: tab.onBlack
            text: tab.agent.state === "preparing" ? "Preparing the workspace. The terminal appears when the agent starts." : "Starting\u2026"
        }
    }
}
