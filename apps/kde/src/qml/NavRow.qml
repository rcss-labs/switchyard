import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T

/// A place to go to in a sidebar. `on` is the one shown; `count` is a number at the right, orange when `loud`.
T.ItemDelegate {
    id: n
    property string count: ""
    property bool loud: false
    /// The objectName of the number, for one that is looked for by name.
    property string countName: ""
    property bool on: false
    implicitHeight: Look.control; hoverEnabled: true
    Layout.fillWidth: true
    highlighted: on
    Accessible.role: Accessible.Button
    Accessible.name: count === "" ? text : text + ", " + count
    contentItem: RowLayout {
        spacing: 10
        Glyph { source: n.icon.name; Layout.leftMargin: 10; color: n.on ? Look.ink : Look.quiet }
        Words { text: n.text; Layout.fillWidth: true; font.weight: n.on ? Font.DemiBold : Font.Normal }
        Rectangle {
            objectName: n.countName
            visible: n.count !== ""; Layout.rightMargin: 8
            implicitWidth: Math.max(22, ct.implicitWidth + 12); implicitHeight: Look.size(20); radius: height / 2
            color: n.loud ? Brand.signalOrange : Look.pick
            Words { id: ct; anchors.centerIn: parent; small: true; text: n.count; font.weight: Font.DemiBold; color: n.loud ? Brand.carbon : Look.ink }
        }
    }
    background: Rectangle { radius: Look.radius; color: n.on ? Look.pick : n.hovered ? Look.hover : "transparent"; border.width: n.visualFocus ? 2 : 0; border.color: Look.focus }
}
