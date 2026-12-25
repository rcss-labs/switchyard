import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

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
    readonly property bool marked: app.plan.marked === key
    /// A step on the page of its own agent: no goal above it to stand under, and no word on where it comes from.
    readonly property bool alone: row.alone === true
    readonly property color quiet: Look.quiet
    objectName: "plan_" + key
    implicitHeight: body.implicitHeight + (isGroup ? Look.l : Look.s) + (row.last ? Look.m : 0)

    HoverHandler { id: hover }

    function mark(state) {
        if (state === "done") return Look.toneInk("teal")
        if (state === "running") return Look.toneDot("good") // orange is for what waits for the owner
        if (state === "failed") return Look.toneInk("bad")
        if (state === "waiting" || state === "stale") return Look.toneInk("attention")
        return line.quiet
    }

    // The card: the goal is its top, its last line its bottom.
    Item {
        visible: !line.isGroup
        anchors.fill: parent
        anchors.bottomMargin: line.row.last ? Look.m : 0
        clip: true
        Rectangle {
            anchors.fill: parent
            anchors.topMargin: line.isGoal || line.row.first === true ? 0 : -radius
            anchors.bottomMargin: line.row.last ? 0 : -radius
            radius: Look.cardRadius
            color: line.marked ? Qt.tint(Look.card, Qt.alpha(Look.focus, 0.3)) : Look.card
            border.color: line.current ? Look.focus : Look.line
        }
    }
    DropArea {
        anchors.fill: parent
        enabled: line.isGoal || line.isGroup
        keys: ["switchyard-plan-goal"]
        onDropped: (drop) => app.plan.drop(drop.source.goalId, line.key)
        Rectangle { anchors.fill: parent; visible: parent.containsDrag; color: Qt.alpha(Look.focus, 0.25) }
    }
    // A handler of the line sees the click of its buttons too: that one is the button's alone.
    function onButton(at) {
        let item = line
        while (item) {
            const child = item.childAt(at.x, at.y)
            if (!child) return false
            if (child instanceof T.AbstractButton) return true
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
            leftMargin: line.isGroup ? 0 : Look.l; rightMargin: line.isGroup ? 0 : Look.m
            topMargin: line.isGroup ? Look.l : Look.xs
        }
        spacing: 0

        RowLayout {
            visible: line.isGroup
            Layout.fillWidth: true
            spacing: Look.s
            Words { text: line.isGroup ? line.row.title : ""; font.pixelSize: Look.size(15); font.weight: Font.DemiBold; Layout.maximumWidth: body.width * 0.6 }
            Words { text: line.isGroup ? line.row.note : ""; quiet: true; Layout.fillWidth: true }
            ActionButton {
                objectName: "planMore"
                kind: "ghost"; tip: "More"; icon.name: "overflow-menu"
                implicitHeight: Look.size(28); implicitWidth: implicitHeight
                Accessible.name: line.isGroup ? "More for the group " + line.row.title : ""
                onClicked: line.screen.menuFor(line.row)
            }
        }

        RowLayout {
            visible: line.isGoal
            Layout.fillWidth: true
            Glyph { source: line.isGoal && line.row.open ? "arrow-down" : "arrow-right"; size: 16 }
            Words {
                objectName: "planGoalTitle"
                font.weight: Font.DemiBold
                text: line.isGoal ? line.row.title : ""
                opacity: line.isGoal && line.row.hidden ? 0.5 : 1
                // Only what is left: a long title never pushes out the rest.
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.minimumWidth: Look.size(108)
                // Dragged onto another goal, its agent works for that one; onto a group, it moves there.
                DragHandler { id: drag; target: null; onActiveChanged: active ? handle.Drag.start() : handle.Drag.drop() }
                Item {
                    id: handle
                    property string goalId: line.isGoal ? line.row.id : ""
                    x: drag.centroid.position.x
                    y: drag.centroid.position.y
                    Drag.keys: ["switchyard-plan-goal"]
                    Drag.source: handle
                    Rectangle { visible: drag.active; color: Look.pick; radius: Look.radius; width: dragged.implicitWidth + Look.l; height: Look.control; Words { id: dragged; anchors.centerIn: parent; text: line.isGoal ? line.row.title : "" } }
                }
            }
            Words { text: line.isGoal ? line.row.note : ""; quiet: true; small: true }
            Words { text: line.isGoal ? line.row.count : ""; quiet: true }
            Words {
                objectName: "planAlerts"
                visible: text !== ""
                text: line.isGoal ? line.row.alerts : ""
                color: line.mark("failed")
            }
            Words {
                objectName: "planAskState"
                readonly property string said: line.isGoal && app.plan.asking >= 0 && line.row.sessions.length > 0 ? line.row.sessions.map(s => app.plan.askState(s.id)).filter(t => t !== "").join(" ") : ""
                visible: said !== ""
                text: said
                quiet: true
                Layout.maximumWidth: body.width * 0.35
            }
            ActionButton {
                objectName: "planAsk"
                kind: "ghost"
                implicitHeight: Look.size(28)
                readonly property var askable: line.isGoal ? line.row.sessions.filter(s => s.askable) : []
                visible: askable.length > 0
                text: "Ask for its plan"
                Accessible.name: line.isGoal ? "Ask for its plan: " + line.row.title : text
                onClicked: askable.length === 1 ? app.plan.ask(askable[0].id) : line.screen.chooseAgent("Ask for its plan", askable, (id) => app.plan.ask(id))
            }
            ActionButton {
                objectName: "planMore"
                kind: "ghost"; tip: "More"; icon.name: "overflow-menu"
                implicitHeight: Look.size(28); implicitWidth: implicitHeight
                Accessible.name: line.isGoal ? "More for the goal " + line.row.title : ""
                onClicked: line.screen.menuFor(line.row)
            }
        }

        RowLayout {
            visible: line.isDone
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.preferredHeight: Look.size(28)
            Glyph { source: line.isDone && line.row.open ? "arrow-down" : "arrow-right"; size: 16 }
            Words { objectName: "planDoneFold"; text: line.isDone ? line.row.title : ""; quiet: true; Layout.fillWidth: true }
        }

        RowLayout {
            visible: line.isStep
            Layout.fillWidth: true
            Layout.leftMargin: line.alone ? 0 : Look.l
            spacing: Look.s
            Rectangle {
                objectName: "planStepDot"
                implicitWidth: Look.size(10); implicitHeight: implicitWidth; radius: width / 2
                readonly property string state: line.isStep ? line.row.state : ""
                color: state === "done" || state === "running" || state === "failed" ? line.mark(state) : "transparent"
                border.color: line.mark(state)
                border.width: 2
            }
            Words {
                objectName: "planStepTitle"
                text: line.isStep ? line.row.title : ""
                // On its agent's page a step is read whole.
                wrapMode: line.alone ? Text.Wrap : Text.NoWrap
                maximumLineCount: line.alone ? 3 : 1
                elide: Text.ElideRight
                font.strikeout: line.isStep && line.row.state === "skipped"
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.minimumWidth: Look.size(line.alone ? 200 : 108)
            }
            Words { visible: !line.alone; text: line.isStep ? line.row.source : ""; quiet: true; small: true; Layout.alignment: Qt.AlignBaseline }
            // Who, since when and why: only a name is cut, the rest is whole.
            RowLayout {
                id: status
                objectName: "planStepText"
                readonly property string text: line.isStep ? line.row.text : ""
                readonly property bool waiting: line.isStep && line.row.state === "waiting"
                readonly property color ink: line.isStep && (line.row.state === "failed" || line.row.state === "stale") ? line.mark(line.row.state) : line.quiet
                Layout.fillWidth: false
                Layout.maximumWidth: body.width * 0.6
                spacing: Look.xs
                Words {
                    Layout.alignment: Qt.AlignBaseline
                    text: !line.isStep ? "" : (line.row.state === "done" ? "\u2713 " : "") + line.row.head
                    color: status.ink
                    wrapMode: Text.Wrap
                    Layout.maximumWidth: body.width * 0.45
                }
                Words {
                    Layout.alignment: Qt.AlignBaseline
                    objectName: "planStepWho"
                    visible: text !== ""
                    text: !line.isStep || line.row.who === "" ? "" : (status.waiting ? "" : "\u00b7 ") + line.row.who
                    color: status.ink
                    // What is waited for is the why: all of it. A name may be cut.
                    wrapMode: status.waiting ? Text.Wrap : Text.NoWrap
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                    Layout.maximumWidth: Math.min(implicitWidth, body.width * 0.3)
                }
                Words {
                    Layout.alignment: Qt.AlignBaseline
                    objectName: "planStepTail"
                    visible: text !== ""
                    text: !line.isStep || line.row.tail === "" ? "" : "\u00b7 " + line.row.tail
                    color: status.ink
                    Layout.minimumWidth: implicitWidth
                }
            }
            ActionButton {
                objectName: "planAnswer"
                implicitHeight: Look.size(28)
                visible: line.isStep && line.row.answer !== ""
                text: "Answer"
                Accessible.name: line.isStep ? "Answer: " + line.row.title : text
                onClicked: app.plan.answer(line.row.answer)
            }
            ActionButton {
                objectName: "planOpen"
                implicitHeight: Look.size(28)
                visible: line.isStep && line.row.state === "failed" && line.row.openable
                text: "Open"
                Accessible.name: line.isStep ? "Open: " + line.row.title : text
                onClicked: app.plan.open(line.row.goal, line.row.step)
            }
            ActionButton {
                objectName: "planMore"
                kind: "ghost"; tip: "More"; icon.name: "overflow-menu"
                implicitHeight: Look.size(28); implicitWidth: implicitHeight
                Accessible.name: line.isStep ? "Set the state of " + line.row.title : ""
                // On its agent's page a menu shows only where the owner is; it is there for the keyboard all the same.
                opacity: !line.alone || hover.hovered || line.current || activeFocus ? 1 : 0
                onClicked: line.screen.menuFor(line.row)
            }
        }
        Repeater {
            model: line.isStep ? [line.row.note, line.row.said].filter(t => t !== "") : []
            Words {
                required property string modelData
                Layout.fillWidth: true
                Layout.leftMargin: line.alone ? Look.xl : Look.xl + Look.l
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
                quiet: true
                small: true
                text: modelData
            }
        }
    }
}
