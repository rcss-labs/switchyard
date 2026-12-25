import QtQuick

/// Small orange count or "New" marker. Carbon Black text on Signal Orange; sized from its text so it never clips.
Rectangle {
    property alias text: label.text
    implicitHeight: Math.max(Look.size(20), label.implicitHeight + Look.xs)
    implicitWidth: Math.max(implicitHeight, label.implicitWidth + Look.m)
    radius: height / 2
    color: Brand.signalOrange
    Words {
        id: label
        anchors.centerIn: parent
        small: true
        color: Brand.carbon
        font.weight: Font.DemiBold
    }
}
