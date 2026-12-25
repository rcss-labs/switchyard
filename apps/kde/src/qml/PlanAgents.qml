import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// The Plan screen's left column: whose plan is on screen. The order and the grouping are the model's.
Rectangle {
    id: column
    color: "transparent"

    function forceActiveFocus() { list.forceActiveFocus() }

    Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Look.line }
    ListView {
        id: list
        objectName: "planAgents"
        anchors { fill: parent; leftMargin: Look.s; rightMargin: Look.s + 1 }
        topMargin: Look.m
        bottomMargin: Look.m
        clip: true
        activeFocusOnTab: true
        boundsBehavior: Flickable.StopAtBounds
        QQC2.ScrollBar.vertical: ThinBar {}
        model: app.plan.agentRows
        keyNavigationEnabled: false
        Accessible.name: "Agents on the plan"
        Keys.onUpPressed: app.plan.chooseNext(-1)
        Keys.onDownPressed: app.plan.chooseNext(1)
        currentIndex: -1
        Accessible.role: Accessible.List
        // To the chosen row when the choice changes or the screen opens, and at no other time: the owner scrolls.
        // Later: moving a list while it makes its delegates frees rows it still holds (a crash).
        property string revealed: ""
        function reveal() {
            const id = app.plan.chosen
            const row = app.plan.agentRows.rowOf(id === "all" || id === "none" ? id : "a:" + id)
            if (row >= 0) positionViewAtIndex(row, ListView.Contain)
        }
        function follow() {
            if (revealed === app.plan.chosen) return
            revealed = app.plan.chosen
            Qt.callLater(reveal)
        }
        onVisibleChanged: if (visible) { revealed = ""; follow() }
        Component.onCompleted: follow()
        Connections { target: app.plan; function onChanged() { list.follow() } }
        delegate: T.ItemDelegate {
            id: item
            required property var row
            readonly property bool head: row.kind === "head"
            readonly property bool picked: !head && app.plan.chosen === row.id
            objectName: head ? "planAgentsHead" : "planAgent_" + row.id
            width: list.width
            implicitHeight: head ? Look.size(34) : Look.size(32)
            enabled: !head
            hoverEnabled: true
            focusPolicy: Qt.NoFocus
            onClicked: { list.forceActiveFocus(); app.plan.choose(row.id) }
            Accessible.role: head ? Accessible.StaticText : Accessible.ListItem
            Accessible.name: head ? row.name : [row.name, row.group, row.count ? row.count.replace("/", " of ") + " done" : "",
                                                row.badge ? row.badge + " waiting for you" : ""].filter(t => !!t).join(", ")
            Accessible.selectable: !head
            Accessible.selected: picked
            // The list has the keyboard; a screen reader follows the chosen row.
            Accessible.focused: picked && list.activeFocus
            Accessible.onPressAction: if (!head) item.clicked()
            QQC2.ToolTip.visible: hovered && name.truncated
            QQC2.ToolTip.delay: 600
            QQC2.ToolTip.text: head ? "" : app.plainText(row.name)
            background: Rectangle {
                radius: 8
                color: item.picked ? Look.pick : item.hovered && !item.head ? Look.hover : "transparent"
                border.width: item.picked && list.activeFocus ? 2 : 0
                border.color: Look.focus
            }
            contentItem: Item {
                Words {
                    visible: item.head
                    anchors { left: parent.left; bottom: parent.bottom; leftMargin: Look.s; bottomMargin: 5 }
                    text: item.head ? item.row.name : ""
                    small: true
                    quiet: true
                    font.weight: Font.DemiBold
                }
                RowLayout {
                    visible: !item.head
                    anchors { fill: parent; leftMargin: Look.s; rightMargin: Look.s }
                    spacing: Look.s
                    Rectangle {
                        visible: item.row.kind === "agent"
                        implicitWidth: 8; implicitHeight: 8; radius: 4
                        color: Look.toneDot(item.row.tone || "")
                    }
                    Words {
                        id: name
                        Layout.fillWidth: true
                        Layout.preferredWidth: 0
                        text: item.head ? "" : item.row.name
                        font.weight: item.picked ? Font.DemiBold : Font.Normal
                    }
                    Words { text: item.head ? "" : item.row.count; small: true; quiet: true }
                    Badge { visible: !item.head && item.row.badge > 0; text: item.head ? "" : item.row.badge }
                }
            }
        }
    }
}
