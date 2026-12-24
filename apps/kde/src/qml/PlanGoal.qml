import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One line of the plan: a group, a goal or a step. The lines of a goal make one card. All texts are agents' texts: plain.
Item {
    id: line
    required property var row
    required property string key
    required property int index
    /// The keyboard is on this line.
    property bool current: false
    /// The page: what the menus and dialogs hang on.
    property var screen
    readonly property bool isGroup: row.kind === "group"
    readonly property bool isGoal: row.kind === "goal"
    readonly property bool isStep: row.kind === "step"
    readonly property bool isDone: row.kind === "done"
    readonly property bool dark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
    readonly property bool marked: app.plan.marked === key
    readonly property color quiet: Qt.alpha(Kirigami.Theme.textColor, 0.68)
    objectName: "plan_" + key
    implicitHeight: body.implicitHeight + (isGroup ? Kirigami.Units.largeSpacing : Kirigami.Units.smallSpacing)
                    + (row.last ? Kirigami.Units.largeSpacing : 0)

    function mark(state) {
        if (state === "done") return Brand.tealInk(line.dark)
        if (state === "running") return Brand.signalOrange
        if (state === "failed") return Brand.status(line.dark).problem === "#FFA14D" ? "#FF8F85" : "#B3261E"
        if (state === "waiting" || state === "stale") return line.dark ? "#FACC15" : "#A16207"
        return line.quiet
    }

    // The card: the goal is its top, its last line its bottom.
    Item {
        visible: !line.isGroup
        anchors.fill: parent
        anchors.bottomMargin: line.row.last ? Kirigami.Units.largeSpacing : 0
        clip: true
        Rectangle {
            anchors.fill: parent
            anchors.topMargin: line.isGoal ? 0 : -radius
            anchors.bottomMargin: line.row.last ? 0 : -radius
            radius: Kirigami.Units.cornerRadius * 2
            color: line.marked ? Qt.tint(Kirigami.Theme.alternateBackgroundColor, Qt.alpha(Kirigami.Theme.highlightColor, 0.3)) : Kirigami.Theme.alternateBackgroundColor
            border.color: line.current ? Kirigami.Theme.highlightColor : Qt.alpha(Kirigami.Theme.textColor, 0.12)
        }
    }
    DropArea {
        anchors.fill: parent
        enabled: line.isGoal || line.isGroup
        keys: ["switchyard-plan-goal"]
        onDropped: (drop) => app.plan.drop(drop.source.goalId, line.key)
        Rectangle { anchors.fill: parent; visible: parent.containsDrag; color: Qt.alpha(Kirigami.Theme.highlightColor, 0.25) }
    }
    // A handler of the line sees the click of its buttons too: that one is the button's alone.
    function onButton(at) {
        let item = line
        while (item) {
            const child = item.childAt(at.x, at.y)
            if (!child) return false
            if (child instanceof QQC2.AbstractButton) return true
            at = item.mapToItem(child, at.x, at.y)
            item = child
        }
        return false
    }
    TapHandler {
        onTapped: (point) => {
            if (line.onButton(point.position)) return
            line.screen.pick(line.index)
            if (line.isGoal) app.plan.toggle(line.row.id)
            else if (line.isStep) app.plan.open(line.row.goal, line.row.step)
            else if (line.isDone) app.plan.unfold(line.row.goal)
        }
    }
    TapHandler { acceptedButtons: Qt.RightButton; enabled: !line.isDone; onTapped: line.screen.menuFor(line.row) }

    ColumnLayout {
        id: body
        anchors {
            left: parent.left; right: parent.right; top: parent.top
            leftMargin: line.isGroup ? 0 : Kirigami.Units.largeSpacing; rightMargin: Kirigami.Units.smallSpacing
            topMargin: line.isGroup ? Kirigami.Units.largeSpacing : Kirigami.Units.smallSpacing / 2
        }
        spacing: 0

        RowLayout {
            visible: line.isGroup
            Layout.fillWidth: true
            Kirigami.Heading { level: 4; textFormat: Text.PlainText; elide: Text.ElideRight; text: line.isGroup ? line.row.title : ""; Layout.maximumWidth: body.width * 0.6 }
            QQC2.Label { textFormat: Text.PlainText; text: line.isGroup ? line.row.note : ""; color: line.quiet; elide: Text.ElideRight; Layout.fillWidth: true }
            QQC2.ToolButton {
                objectName: "planMore"
                padding: 0
                implicitHeight: Kirigami.Units.gridUnit * 1.4
                icon.name: "overflow-menu"
                Accessible.name: line.isGroup ? "More for the group " + line.row.title : ""
                onClicked: line.screen.menuFor(line.row)
            }
        }

        RowLayout {
            visible: line.isGoal
            Layout.fillWidth: true
            Kirigami.Icon {
                source: line.isGoal && line.row.open ? "arrow-down" : "arrow-right"
                implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth
            }
            QQC2.Label {
                objectName: "planGoalTitle"
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.bold: true
                text: line.isGoal ? line.row.title : ""
                opacity: line.isGoal && line.row.hidden ? 0.5 : 1
                // Only what is left: a long title never pushes out the rest.
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.minimumWidth: Kirigami.Units.gridUnit * 6
                // Dragged onto another goal, its agent works for that one; onto a group, it moves there.
                DragHandler { id: drag; target: null; onActiveChanged: active ? handle.Drag.start() : handle.Drag.drop() }
                Item {
                    id: handle
                    property string goalId: line.isGoal ? line.row.id : ""
                    x: drag.centroid.position.x
                    y: drag.centroid.position.y
                    Drag.keys: ["switchyard-plan-goal"]
                    Drag.source: handle
                    QQC2.Label { visible: drag.active; textFormat: Text.PlainText; text: line.isGoal ? line.row.title : ""; background: Rectangle { color: Kirigami.Theme.highlightColor } }
                }
            }
            QQC2.Label { textFormat: Text.PlainText; text: line.isGoal ? line.row.note : ""; color: line.quiet; font: Kirigami.Theme.smallFont }
            QQC2.Label { textFormat: Text.PlainText; text: line.isGoal ? line.row.count : ""; color: line.quiet }
            QQC2.Label {
                objectName: "planAlerts"
                visible: text !== ""
                textFormat: Text.PlainText
                text: line.isGoal ? line.row.alerts : ""
                color: line.mark("failed")
            }
            QQC2.Label {
                objectName: "planAskState"
                readonly property string said: line.isGoal && app.plan.asking >= 0 && line.row.sessions.length > 0 ? line.row.sessions.map(s => app.plan.askState(s.id)).filter(t => t !== "").join(" ") : ""
                visible: said !== ""
                textFormat: Text.PlainText
                text: said
                color: line.quiet
                elide: Text.ElideRight
                Layout.maximumWidth: body.width * 0.35
            }
            QQC2.ToolButton {
                objectName: "planAsk"
                readonly property var askable: line.isGoal ? line.row.sessions.filter(s => s.askable) : []
                visible: askable.length > 0
                text: "Ask for its plan"
                Accessible.name: line.isGoal ? "Ask for its plan: " + line.row.title : text
                onClicked: askable.length === 1 ? app.plan.ask(askable[0].id) : line.screen.chooseAgent("Ask for its plan", askable, (id) => app.plan.ask(id))
            }
            QQC2.ToolButton {
                objectName: "planMore"
                padding: 0
                implicitHeight: Kirigami.Units.gridUnit * 1.4
                icon.name: "overflow-menu"
                Accessible.name: line.isGoal ? "More for the goal " + line.row.title : ""
                onClicked: line.screen.menuFor(line.row)
            }
        }

        RowLayout {
            visible: line.isDone
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Kirigami.Icon { source: line.isDone && line.row.open ? "arrow-down" : "arrow-right"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
            QQC2.Label { objectName: "planDoneFold"; textFormat: Text.PlainText; text: line.isDone ? line.row.title : ""; color: line.quiet; Layout.fillWidth: true }
        }

        RowLayout {
            visible: line.isStep
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Rectangle {
                implicitWidth: Math.round(Kirigami.Units.gridUnit * 0.55); implicitHeight: implicitWidth; radius: width / 2
                readonly property string state: line.isStep ? line.row.state : ""
                color: state === "done" || state === "running" || state === "failed" ? line.mark(state) : "transparent"
                border.color: line.mark(state)
                border.width: 2
            }
            QQC2.Label {
                objectName: "planStepTitle"
                textFormat: Text.PlainText
                elide: Text.ElideRight
                text: line.isStep ? line.row.title : ""
                font.strikeout: line.isStep && line.row.state === "skipped"
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.minimumWidth: Kirigami.Units.gridUnit * 6
            }
            QQC2.Label { textFormat: Text.PlainText; text: line.isStep ? line.row.source : ""; color: line.quiet; font: Kirigami.Theme.smallFont; opacity: 0.8 }
            // Who, since when and why: only a name is cut, the rest is whole.
            RowLayout {
                id: status
                objectName: "planStepText"
                readonly property string text: line.isStep ? line.row.text : ""
                readonly property bool waiting: line.isStep && line.row.state === "waiting"
                readonly property color ink: line.isStep && (line.row.state === "failed" || line.row.state === "stale") ? line.mark(line.row.state) : line.quiet
                Layout.fillWidth: false
                Layout.maximumWidth: body.width * 0.6
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label {
                    textFormat: Text.PlainText
                    text: !line.isStep ? "" : (line.row.state === "done" ? "\u2713 " : "") + line.row.head
                    color: status.ink
                    wrapMode: Text.Wrap
                    Layout.maximumWidth: body.width * 0.45
                }
                QQC2.Label {
                    objectName: "planStepWho"
                    visible: text !== ""
                    textFormat: Text.PlainText
                    text: !line.isStep || line.row.who === "" ? "" : (status.waiting ? "" : "\u00b7 ") + line.row.who
                    color: status.ink
                    // What is waited for is the why: all of it. A name may be cut.
                    wrapMode: status.waiting ? Text.Wrap : Text.NoWrap
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                    Layout.maximumWidth: Math.min(implicitWidth, body.width * 0.3)
                }
                QQC2.Label {
                    objectName: "planStepTail"
                    visible: text !== ""
                    textFormat: Text.PlainText
                    text: !line.isStep || line.row.tail === "" ? "" : "\u00b7 " + line.row.tail
                    color: status.ink
                    Layout.minimumWidth: implicitWidth
                }
            }
            QQC2.Button {
                objectName: "planAnswer"
                implicitHeight: Kirigami.Units.gridUnit * 1.5
                visible: line.isStep && line.row.answer !== ""
                text: "Answer"
                Accessible.name: line.isStep ? "Answer: " + line.row.title : text
                onClicked: app.plan.answer(line.row.answer)
            }
            QQC2.Button {
                objectName: "planOpen"
                implicitHeight: Kirigami.Units.gridUnit * 1.5
                visible: line.isStep && line.row.state === "failed" && line.row.openable
                text: "Open"
                Accessible.name: line.isStep ? "Open: " + line.row.title : text
                onClicked: app.plan.open(line.row.goal, line.row.step)
            }
            QQC2.ToolButton {
                objectName: "planMore"
                padding: 0
                implicitHeight: Kirigami.Units.gridUnit * 1.4
                icon.name: "overflow-menu"
                Accessible.name: line.isStep ? "Set the state of " + line.row.title : ""
                onClicked: line.screen.menuFor(line.row)
            }
        }
        Repeater {
            model: line.isStep ? [line.row.note, line.row.said].filter(t => t !== "") : []
            QQC2.Label {
                required property string modelData
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.gridUnit * 2
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
                color: line.quiet
                font: Kirigami.Theme.smallFont
                text: modelData
            }
        }
    }
}
