import QtQuick
import QtQuick.Controls as QQC2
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
    implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
    radius: Kirigami.Units.cornerRadius
    color: Qt.alpha(Kirigami.Theme.textColor, 0.045)

    ColumnLayout {
        id: column
        x: Kirigami.Units.largeSpacing
        y: Kirigami.Units.largeSpacing
        width: parent.width - Kirigami.Units.largeSpacing * 2
        spacing: Kirigami.Units.smallSpacing * 1.5
        RowLayout {
            Kirigami.Heading { level: 4; text: "Steps"; Layout.fillWidth: true }
            QQC2.Label {
                visible: box.running && text !== ""
                textFormat: Text.PlainText
                text: app.progress.elapsed(box.card.since || 0, app.progress.now)
                font: Kirigami.Theme.smallFont
                opacity: 0.7
            }
        }
        QQC2.Label { objectName: "stepsLine"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: box.line; opacity: 0.8 }
        ProgressBar { visible: (box.card.total || 0) > 0; Layout.fillWidth: true; done: box.card.done || 0; total: box.card.total || 0 }
        Repeater {
            model: box.lists.length
            ColumnLayout {
                id: list
                required property int index
                readonly property var entry: box.lists[index] || ({ steps: [] })
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label { visible: text !== ""; textFormat: Text.PlainText; text: list.entry.heading || ""; font.bold: true; opacity: 0.7; Layout.topMargin: Kirigami.Units.smallSpacing }
                QQC2.ToolButton {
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
                        spacing: Kirigami.Units.smallSpacing * 2
                        Item {
                            Layout.alignment: Qt.AlignTop
                            implicitWidth: Kirigami.Units.iconSizes.small
                            implicitHeight: Kirigami.Units.iconSizes.small
                            Accessible.name: step.done ? "Done" : step.now ? "Now" : "Next"
                            Kirigami.Icon { anchors.fill: parent; visible: step.done; source: "checkmark"; color: Kirigami.Theme.disabledTextColor; isMask: true }
                            Rectangle {
                                anchors.centerIn: parent
                                visible: !step.done
                                width: parent.width * 0.6
                                height: width
                                radius: width / 2
                                color: step.now ? Brand.signalOrange : "transparent"
                                border.width: step.now ? 0 : 1.5
                                border.color: Kirigami.Theme.disabledTextColor
                            }
                        }
                        QQC2.Label {
                            objectName: "step_" + list.entry.worker + "_" + step.index
                            readonly property string plain: text
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            textFormat: Text.PlainText
                            text: step.value.text || ""
                            opacity: step.done ? 0.6 : 1
                            font.bold: step.now
                        }
                    }
                }
                QQC2.Label { visible: list.entry.more > 0; textFormat: Text.PlainText; text: "\u2026and " + list.entry.more + " more"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
            }
        }
    }
}
