import QtQuick
import QtQuick.Layouts

/// The tab of an engine that is paused: its conversation to read, and the way back to it. It takes no typing.
/// It lies where the terminal is; the page hides the terminal, which goes on as it was.
Rectangle {
    id: paused
    objectName: "pausedEngine"
    color: Look.page
    property string agentId
    /// The tab that is looked at: {agent, name, resetsAt}; empty while none is.
    property var tab: ({})
    /// Core would take a switch of this agent.
    property bool offered: true
    /// A switch waits or is under way: no other one is offered.
    property bool switching: false
    /// How much of this area, from the right, a panel covers.
    property real covered: 0
    readonly property real inset: width - covered >= Look.size(200) ? covered : 0
    signal continueAsked(string engine, string name)

    // Read anew only when another tab is chosen: not on every report of the agent, nor when the page comes back into view.
    readonly property string key: tab.agent ? agentId + "/" + tab.agent : ""
    onKeyChanged: if (key !== "") { list.opened = ({}); app.engineSwitch.read(agentId, tab.agent) }

    readonly property bool limited: !!tab.resetsAt && tab.resetsAt.getTime() > app.limits.now

    ColumnLayout {
        anchors { fill: parent; rightMargin: paused.inset }
        spacing: 0
        RowLayout {
            visible: app.engineSwitch.readProblem !== ""
            Layout.fillWidth: true
            Layout.margins: Look.l
            spacing: Look.m
            Words {
                objectName: "pausedProblem"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: Look.toneInk("bad")
                text: app.plainText(app.engineSwitch.readProblem)
            }
            ActionButton {
                objectName: "pausedRetry"
                text: "Try again"
                icon.name: "view-refresh"
                onClicked: app.engineSwitch.readAgain()
            }
        }
        Words {
            objectName: "pausedLoading"
            visible: app.engineSwitch.loading
            Layout.alignment: Qt.AlignHCenter
            Layout.margins: Look.l
            quiet: true
            text: "Loading..."
        }
        Words {
            objectName: "pausedEmpty"
            visible: list.count === 0 && !app.engineSwitch.loading && app.engineSwitch.readProblem === ""
            Layout.alignment: Qt.AlignHCenter
            Layout.margins: Look.l
            quiet: true
            text: "No messages to show."
        }
        ConversationList {
            id: list
            objectName: "pausedList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: app.engineSwitch.messages
            agentName: paused.tab.name || ""
            columnWidth: Math.max(0, Math.min(760, width - Look.xl * 2))
            folding: true
            earlier: app.engineSwitch.earlier
            earlierName: "pausedEarlier"
            cutNote: "The rest of this message is not shown."
            onEarlierAsked: app.engineSwitch.readEarlier()
            Connections {
                target: app.engineSwitch
                function onReadLoaded() { Qt.callLater(() => { list.forceLayout(); list.positionViewAtEnd() }) }
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.m
            Layout.bottomMargin: Look.m
            spacing: Look.m
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Look.xs
                Words { objectName: "pausedLine"; Layout.fillWidth: true; wrapMode: Text.Wrap; text: (paused.tab.name || "") + " is paused." }
                Words {
                    objectName: "pausedNewAt"
                    visible: paused.limited
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    quiet: true
                    text: paused.limited ? "New at " + app.limits.clock(paused.tab.resetsAt, app.limits.now) : ""
                }
            }
            ActionButton {
                objectName: "continueHere"
                visible: paused.offered
                enabled: !paused.switching
                kind: "primary"
                text: "Continue here"
                onClicked: paused.continueAsked(paused.tab.agent, paused.tab.name)
            }
        }
    }
}
