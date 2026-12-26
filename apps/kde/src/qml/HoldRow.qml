import QtQuick
import QtQuick.Layouts

/// The row above the Inbox: a meeting, the next one, held notifications or a calendar that needs the owner. The words
/// are chosen in C++ (calendar.h). A title in them is a stranger's text: Words shows it as plain text.
Rectangle {
    id: row
    objectName: "holdRow"
    signal settingsRequested()
    readonly property var said: app.calendar.row
    readonly property bool warns: said.action === "settings"
    visible: (said.text || "") !== ""
    implicitHeight: grid.implicitHeight + Look.m * 2
    radius: Look.radius
    color: Look.toneWash(warns ? "attention" : "")

    GridLayout {
        id: grid
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.l; rightMargin: Look.m }
        // The button goes under the words where the window has no room for both.
        columns: width >= Look.size(520) ? 2 : 1
        columnSpacing: Look.l
        rowSpacing: Look.s
        Words {
            objectName: "holdRowText"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            wrapMode: Text.Wrap
            font.weight: Font.Medium
            text: (row.warns ? "\u25b2 " : "") + (row.said.text || "")
            Accessible.role: Accessible.StaticText
            Accessible.name: row.said.text || ""
        }
        ActionButton {
            objectName: "holdRowButton"
            Layout.alignment: Qt.AlignRight
            visible: (row.said.button || "") !== ""
            text: row.said.button || ""
            onClicked: row.warns ? row.settingsRequested() : app.calendar.actOnRow()
        }
    }
}
