import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The first card of the agent's Info panel: what it does now, its steps and those of its subagents.
Rectangle {
    id: box
    required property var agent
    readonly property bool running: agent.state === "running"
    readonly property bool active: app.progress.supported && (running || agent.state === "waiting_on_me")
    readonly property var card: app.progress.card.id === agent.id ? app.progress.card : ({})
    readonly property var lists: card.lists || []
    /// One that waits keeps its list and shows the question in place of the line.
    readonly property string line: running ? card.line || "" : agent.waitingWords || ""
    readonly property string agentId: active ? agent.id : ""
    property string watched: ""
    function watch() {
        if (watched === agentId) return
        if (watched !== "") app.progress.unwatch(watched)
        watched = agentId
        if (watched !== "") app.progress.watch(watched)
    }
    onAgentIdChanged: watch()
    Component.onCompleted: watch()
    Component.onDestruction: if (watched !== "") app.progress.unwatch(watched)

    objectName: "stepsCard"
    visible: active && (lists.length > 0 || (card.total || 0) > 0 || (card.line || "") !== "")
    implicitHeight: column.implicitHeight + Look.m * 2
    radius: Look.cardRadius
    color: Look.card
    border.color: Look.line

    ColumnLayout {
        id: column
        x: Look.m
        y: Look.m
        width: parent.width - Look.m * 2
        spacing: Look.s
        RowLayout {
            Words { text: "Steps"; font.weight: Font.DemiBold; Layout.fillWidth: true }
            Words {
                visible: box.running && text !== ""
                text: app.progress.elapsed(box.card.since || 0, app.progress.now)
                small: true
                quiet: true
            }
        }
        Words { objectName: "stepsLine"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; text: box.line; quiet: true }
        ProgressBar { visible: (box.card.total || 0) > 0; Layout.fillWidth: true; done: box.card.done || 0; total: box.card.total || 0 }
        Repeater {
            model: box.lists.length
            ColumnLayout {
                id: list
                required property int index
                readonly property var entry: box.lists[index] || ({ steps: [] })
                Layout.fillWidth: true
                spacing: Look.xs
                Words { visible: text !== ""; text: list.entry.heading || ""; font.weight: Font.DemiBold; quiet: true; Layout.topMargin: Look.xs }
                ActionButton {
                    kind: "ghost"
                    objectName: "stepsFolded_" + list.entry.worker
                    visible: list.entry.folded > 0
                    icon.name: "arrow-right"
                    text: list.entry.folded + " done"
                    onClicked: app.progress.unfold(list.entry.worker)
                }
                Repeater {
                    // By count, so that a step keeps its row while the list is read again.
                    model: list.entry.steps.length
                    RowLayout {
                        id: step
                        required property int index
                        readonly property var value: list.entry.steps[index] || ({})
                        readonly property bool done: value.state === "done"
                        readonly property bool now: value.state === "in_progress"
                        Layout.fillWidth: true
                        spacing: Look.s
                        Item {
                            Layout.alignment: Qt.AlignTop
                            implicitWidth: Look.size(16)
                            implicitHeight: Look.size(16)
                            Accessible.name: step.done ? "Done" : step.now ? "Now" : "Next"
                            Kirigami.Icon { anchors.fill: parent; visible: step.done; source: "checkmark"; color: Look.quiet; isMask: true }
                            Rectangle {
                                anchors.centerIn: parent
                                visible: !step.done
                                width: parent.width * 0.6
                                height: width
                                radius: width / 2
                                color: step.now ? Brand.signalOrange : "transparent"
                                border.width: step.now ? 0 : 1.5
                                border.color: Look.quiet
                            }
                        }
                        Words {
                            objectName: "step_" + list.entry.worker + "_" + step.index
                            readonly property string plain: text
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            text: step.value.text || ""
                            quiet: step.done
                            font.weight: step.now ? Font.DemiBold : Font.Normal
                        }
                    }
                }
                Words { visible: list.entry.more > 0; text: "\u2026and " + list.entry.more + " more"; small: true; quiet: true }
            }
        }
    }
}
