import QtQuick
import QtQuick.Layouts

/// The header of every full page: title, one line of context, actions at the right.
Item {
    id: h
    property string title
    property string sub
    /// The object name of the title, for a title that tests read.
    property string titleName
    default property alias actions: a.data
    Layout.fillWidth: true
    implicitHeight: Look.header
    RowLayout {
        anchors { fill: parent; leftMargin: Look.xl; rightMargin: Look.xl }
        spacing: Look.l
        ColumnLayout {
            Layout.fillWidth: true; spacing: 3
            Words { objectName: h.titleName; text: h.title; font.pixelSize: Look.size(20); font.weight: Font.DemiBold; Layout.fillWidth: true }
            Words { visible: text !== ""; text: h.sub; quiet: true; Layout.fillWidth: true }
        }
        RowLayout { id: a; spacing: Look.s }
    }
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }
}
