import QtQuick
import QtQuick.Templates as T

/// A line of text to type. `mono` for paths and names of branches.
T.TextField {
    id: f
    property string iconName: ""
    property bool mono: false
    implicitHeight: Look.control; implicitWidth: 260
    leftPadding: iconName ? 34 : 12; rightPadding: 12
    verticalAlignment: TextInput.AlignVCenter
    font.pixelSize: mono ? Look.size(13) : Look.text
    font.family: mono ? "monospace" : Application.font.family
    color: Look.ink; placeholderTextColor: Look.quiet
    selectionColor: Brand.signalOrange; selectedTextColor: Brand.carbon
    selectByMouse: true
    background: Rectangle {
        radius: Look.radius; color: Look.card
        border.width: f.activeFocus ? 2 : 1
        border.color: f.activeFocus ? Look.focus : Look.edge
        Glyph { visible: f.iconName !== ""; source: f.iconName; size: 16; x: 11; anchors.verticalCenter: parent.verticalCenter }
    }
    Text { visible: f.text === "" && f.preeditText === ""; x: f.leftPadding; width: f.width - x - 12; elide: Text.ElideRight; anchors.verticalCenter: parent.verticalCenter; textFormat: Text.PlainText; text: f.placeholderText; font: f.font; color: Look.quiet }
}
