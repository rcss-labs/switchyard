import QtQuick
import QtQuick.Layouts

/// What a page or a list says when it has nothing to show. A button may stand under it.
ColumnLayout {
    id: note
    property string iconName: ""
    property string title
    property string text
    default property alias actions: row.data
    spacing: Look.s
    Glyph { visible: note.iconName !== ""; source: note.iconName; size: 32; Layout.alignment: Qt.AlignHCenter }
    Words { text: note.title; font.pixelSize: Look.size(17); font.weight: Font.DemiBold; wrapMode: Text.Wrap; horizontalAlignment: Text.AlignHCenter; Layout.fillWidth: true }
    Words { visible: note.text !== ""; text: note.text; quiet: true; wrapMode: Text.Wrap; horizontalAlignment: Text.AlignHCenter; Layout.fillWidth: true }
    RowLayout { id: row; spacing: Look.s; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: Look.s }
}
