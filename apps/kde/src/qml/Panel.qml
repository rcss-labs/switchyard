import QtQuick
import QtQuick.Layouts

/// A titled block of a screen: a card with an optional row of controls at the right of the title.
Rectangle {
    id: panel
    property string title
    property alias trailing: trailingRow.data
    default property alias content: body.data
    property int padding: Look.l
    implicitHeight: column.implicitHeight + padding * 2
    implicitWidth: column.implicitWidth + padding * 2
    color: Look.card
    radius: Look.cardRadius
    border.width: 1
    border.color: Look.line

    ColumnLayout {
        id: column
        anchors { fill: parent; margins: panel.padding }
        spacing: Look.s
        RowLayout {
            Layout.fillWidth: true
            visible: panel.title !== "" || trailingRow.children.length > 0
            spacing: Look.m
            Words { text: panel.title; font.pixelSize: Look.size(15); font.weight: Font.DemiBold; Layout.fillWidth: true }
            RowLayout { id: trailingRow; spacing: Look.m }
        }
        ColumnLayout { id: body; Layout.fillWidth: true; spacing: Look.xs }
    }
}
