import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "4 of 7" with its bar: the agent's own count of its steps, no percentage of the work.
RowLayout {
    id: root
    property int done: 0
    property int total: 0
    property string countName: ""
    spacing: Look.s
    Rectangle {
        Layout.fillWidth: true
        implicitHeight: 3
        radius: 2
        color: Qt.alpha(Look.ink, 0.12)
        Rectangle { width: parent.width * (root.total > 0 ? Math.min(1, root.done / root.total) : 0); height: parent.height; radius: 2; color: Look.toneDot("good") }
    }
    Words {
        objectName: root.countName
        small: true
        quiet: true
        text: root.done + " of " + root.total
        Accessible.name: text + " steps done"
    }
}
