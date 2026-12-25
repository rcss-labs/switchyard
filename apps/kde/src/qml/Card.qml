import QtQuick
import QtQuick.Layouts

/// A group of settings or rows. The title is above the box; the rows (SettingRow) bring their own padding and dividers.
ColumnLayout {
    id: card
    property string title
    property string note
    default property alias content: body.data
    spacing: Look.s
    Layout.fillWidth: true
    Words { visible: text !== ""; text: card.title; font.weight: Font.DemiBold; font.pixelSize: Look.size(15) }
    Words { visible: text !== ""; text: card.note; quiet: true; wrapMode: Text.WordWrap; Layout.fillWidth: true; Layout.bottomMargin: 2 }
    Rectangle {
        Layout.fillWidth: true
        implicitHeight: body.implicitHeight
        radius: Look.cardRadius; color: Look.card; border.color: Look.line
        ColumnLayout { id: body; width: parent.width; spacing: 0 }
    }
}
