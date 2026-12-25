import QtQuick

/// Neutral label for agent kind and host.
Rectangle {
    property alias text: label.text
    property alias iconName: icon.source
    implicitHeight: Math.max(Look.size(24), label.implicitHeight + Look.xs)
    implicitWidth: row.implicitWidth + Look.l
    radius: Look.radius
    color: Look.card
    border.width: 1
    border.color: Look.line
    Row {
        id: row
        anchors.centerIn: parent
        spacing: Look.xs
        Glyph { id: icon; visible: source != ""; size: 14; anchors.verticalCenter: parent.verticalCenter }
        Words { id: label; small: true; anchors.verticalCenter: parent.verticalCenter }
    }
}
