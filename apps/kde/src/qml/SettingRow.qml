import QtQuick
import QtQuick.Layouts

/// One setting: its name and explanation at the left, its control at the right, always in the same place. `below` puts a
/// wide control, a path for example, under the name.
Item {
    id: row
    property string label
    property string hint
    property string iconName: ""
    property bool below: false
    /// The name the explanation is found by.
    property alias hintName: note.objectName
    /// The name is the heading of a part of a card, not of one field.
    property bool heading: false
    property alias labelName: title.objectName
    /// What more there is to say, under the explanation.
    property alias more: under.data
    default property alias control: right.data
    Layout.fillWidth: true
    implicitHeight: Math.max(Look.size(56), g.implicitHeight + 24)
    Rectangle { visible: row.y > 0; x: Look.l; width: parent.width - Look.l * 2; height: 1; color: Look.line }
    GridLayout {
        id: g
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.l; rightMargin: Look.l }
        columns: row.below ? 1 : 3
        columnSpacing: Look.m; rowSpacing: Look.s
        Rectangle { visible: row.iconName !== "" && !row.below; implicitWidth: 34; implicitHeight: 34; radius: 8; color: Look.hover; Glyph { anchors.centerIn: parent; source: row.iconName } }
        ColumnLayout {
            Layout.fillWidth: true
            Layout.columnSpan: row.iconName !== "" || row.below ? 1 : 2
            spacing: 3
            Words { id: title; text: row.label; Layout.fillWidth: true; font.weight: row.heading ? Font.DemiBold : Font.Medium; font.pixelSize: row.heading ? Look.size(16) : Look.text; wrapMode: Text.Wrap; lineHeight: 1 }
            Words { id: note; visible: text !== ""; text: row.hint; quiet: true; font.pixelSize: Look.size(13); wrapMode: Text.Wrap; Layout.fillWidth: true; Layout.maximumWidth: 520 }
            ColumnLayout { id: under; visible: children.length > 0; Layout.fillWidth: true; spacing: Look.xs }
        }
        RowLayout { id: right; spacing: Look.s; Layout.fillWidth: row.below; Layout.alignment: Qt.AlignVCenter }
    }
}
