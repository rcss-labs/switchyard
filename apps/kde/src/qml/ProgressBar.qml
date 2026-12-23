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
    spacing: Kirigami.Units.smallSpacing * 1.5
    Rectangle {
        Layout.fillWidth: true
        implicitHeight: 4
        radius: 2
        color: Qt.alpha(Kirigami.Theme.textColor, 0.12)
        Rectangle { width: parent.width * (root.total > 0 ? Math.min(1, root.done / root.total) : 0); height: parent.height; radius: 2; color: Brand.signalOrange }
    }
    QQC2.Label {
        objectName: root.countName
        textFormat: Text.PlainText
        text: root.done + " of " + root.total
        font: Kirigami.Theme.smallFont
        opacity: 0.7
        Accessible.name: text + " steps done"
    }
}
