import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// Small orange count or "New" marker. Carbon Black text on Signal Orange; sized from its text so it never clips.
Rectangle {
    property alias text: label.text
    implicitHeight: label.implicitHeight + Kirigami.Units.smallSpacing
    implicitWidth: Math.max(implicitHeight, label.implicitWidth + Kirigami.Units.largeSpacing)
    radius: height / 2
    color: Brand.signalOrange
    QQC2.Label {
        id: label
        anchors.centerIn: parent
        color: Brand.carbon
        font.bold: true
        font.pointSize: Kirigami.Theme.smallFont.pointSize
    }
}
