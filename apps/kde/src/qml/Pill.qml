import QtQuick

/// A short state in a coloured capsule. `tone` as in Look.toneInk.
Rectangle {
    property string text
    property string tone: ""
    property bool dotted: false
    implicitHeight: Look.size(24); implicitWidth: r.implicitWidth + 18; radius: height / 2
    Accessible.role: Accessible.StaticText
    Accessible.name: text
    color: tone ? Look.toneWash(tone) : Look.hover
    Row {
        id: r; anchors.centerIn: parent; spacing: 6
        Rectangle { visible: dotted; width: 7; height: 7; radius: 4; color: Look.toneDot(tone); anchors.verticalCenter: parent.verticalCenter }
        Words { small: true; text: parent.parent.text; color: Look.toneInk(tone); font.weight: Font.DemiBold; anchors.verticalCenter: parent.verticalCenter }
    }
}
