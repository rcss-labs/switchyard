import QtQuick
import QtQuick.Layouts

/// A switch of the engine that waits or is under way (`Session.switching`): the words and the buttons its phase allows.
/// "finishing" waits for the running turn; "asks" found a conversation that could not be read in full.
Rectangle {
    id: bar
    objectName: "switchBar"
    property var agent: ({})
    readonly property string phase: agent.switchPhase || ""
    readonly property string workingName: nameOf(agent.agent)
    readonly property string nextName: nameOf(agent.switchTo)
    function nameOf(wire) { const kind = app.kindByWire[wire]; return kind ? kind.name : wire || "" }

    visible: phase !== ""
    implicitHeight: row.implicitHeight + Look.m * 2
    color: Qt.tint(Look.page, Look.toneWash("info"))
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }

    /// "Switch now" found conversations that could not be read.
    signal gapsFound(string engine, string name, var gaps)
    /// Marks the answers to "Switch now"; the sheet counts its own from 1.
    readonly property int nowTicket: -1
    /// What Core refused, if it did.
    property string errorMessage: ""
    // Not at each report of the agent: what was refused stays said while the same switch waits.
    readonly property string subject: (agent.id || "") + "/" + phase
    onSubjectChanged: errorMessage = ""
    Connections {
        target: app.engineSwitch
        function onFailed(id, call, message) {
            if (id === bar.agent.id && (call === "sessions.switch_engine" || call === "sessions.switch_cancel")) bar.errorMessage = app.plainText(message)
        }
        function onRefused(id, why, gaps, message, ticket) {
            if (id !== bar.agent.id) return
            if (ticket === bar.nowTicket && why === "gaps") bar.gapsFound(bar.agent.switchTo, bar.nextName, gaps)
            else bar.errorMessage = app.plainText(message)
        }
    }

    RowLayout {
        id: row
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.xl; rightMargin: Look.xl }
        spacing: Look.m
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Look.xs
            Words {
                objectName: "switchBarWords"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: bar.phase === "finishing" ? bar.workingName + " is finishing its task, then " + bar.nextName + " goes on."
                    : bar.phase === "asks" ? "Not all of the conversation could be read:\n" + (bar.agent.switchGaps || []).join("\n")
                    : "Switching to " + bar.nextName + "\u2026"
            }
            Words {
                objectName: "switchError"
                visible: text !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: Look.toneInk("bad")
                text: bar.errorMessage
            }
        }
        ActionButton {
            objectName: "switchNow"
            visible: bar.phase === "finishing"
            kind: "normal"
            text: "Switch now"
            onClicked: { bar.errorMessage = ""; app.engineSwitch.switchTo(bar.agent.id, bar.agent.switchTo, "", "now", false, bar.nowTicket) }
        }
        ActionButton {
            objectName: "switchStay"
            visible: bar.phase === "finishing"
            kind: "primary"
            text: "Stay with " + bar.workingName
            onClicked: { bar.errorMessage = ""; app.engineSwitch.cancel(bar.agent.id) }
        }
        ActionButton {
            objectName: "switchContinue"
            visible: bar.phase === "asks"
            kind: "primary"
            text: "Continue anyway"
            onClicked: { bar.errorMessage = ""; app.engineSwitch.switchTo(bar.agent.id, bar.agent.switchTo, "", "", true) }
        }
        ActionButton {
            objectName: "switchCancel"
            visible: bar.phase === "asks"
            kind: "ghost"
            text: "Cancel"
            onClicked: { bar.errorMessage = ""; app.engineSwitch.cancel(bar.agent.id) }
        }
    }
}
