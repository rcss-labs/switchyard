import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// One column of the board: a name and its tickets.
Rectangle {
    id: column
    property string title
    property alias model: list.model
    property alias delegate: list.delegate
    property alias header: list.header
    Layout.fillHeight: true
    implicitWidth: Look.size(240)
    radius: Look.cardRadius
    color: Look.side
    Accessible.role: Accessible.Grouping
    Accessible.name: title

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Look.s
        spacing: Look.s
        Words { text: column.title; font.weight: Font.DemiBold; Layout.fillWidth: true; Layout.leftMargin: Look.xs }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Look.s
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
        }
    }
}
