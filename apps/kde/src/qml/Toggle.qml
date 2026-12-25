import QtQuick
import QtQuick.Templates as T

/// On or off. The name of the setting is beside it, so give Accessible.name.
T.Switch {
    id: s
    implicitWidth: 40; implicitHeight: 24
    indicator: Rectangle {
        width: 40; height: 22; y: 1; radius: 11
        color: s.checked ? Brand.signalOrange : Look.dark ? "#55534E" : "#BDBAB1"
        Behavior on color { ColorAnimation { duration: 120 } }
        Rectangle { width: 16; height: 16; radius: 8; y: 3; x: s.checked ? 21 : 3; color: "white"; Behavior on x { NumberAnimation { duration: 120; easing.type: Easing.OutCubic } } }
        Rectangle { anchors.fill: parent; anchors.margins: -3; radius: 14; color: "transparent"; border.width: 2; border.color: Look.focus; visible: s.visualFocus }
    }
}
