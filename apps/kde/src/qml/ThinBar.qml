import QtQuick
import QtQuick.Templates as T

/// A narrow scroll bar, only there when something is out of sight.
T.ScrollBar {
    id: b
    implicitWidth: 10; padding: 2; visible: size < 1
    contentItem: Rectangle { implicitWidth: 6; radius: 3; color: Look.edge; opacity: b.pressed ? 1 : b.hovered || b.active ? 0.9 : 0.5 }
}
