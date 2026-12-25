import QtQuick
import QtQuick.Templates as T

/// A check box, alone or with its words. Without words give Accessible.name.
T.CheckBox {
    id: t
    spacing: Look.s
    padding: 0
    implicitWidth: Look.size(18) + (text !== "" ? spacing + words.implicitWidth : 0)
    implicitHeight: Math.max(Look.size(18), text !== "" ? words.implicitHeight : 0)
    opacity: enabled ? 1 : 0.45
    indicator: Rectangle {
        width: Look.size(18); height: width; radius: 4
        y: Math.round((t.height - height) / 2)
        color: t.checked ? Brand.signalOrange : Look.card
        border.width: t.checked ? 0 : 1
        border.color: Look.edge
        Glyph { anchors.centerIn: parent; visible: t.checked; source: "checkmark"; size: 14; color: Brand.carbon }
        Rectangle { anchors.fill: parent; anchors.margins: -3; radius: 7; color: "transparent"; border.width: 2; border.color: Look.focus; visible: t.visualFocus }
    }
    contentItem: Words {
        id: words
        visible: t.text !== ""
        leftPadding: t.indicator.width + t.spacing
        text: t.text
        wrapMode: Text.Wrap
        verticalAlignment: Text.AlignVCenter
    }
}
