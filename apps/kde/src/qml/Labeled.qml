import QtQuick
import QtQuick.Layouts

/// A field of a form in a dialog or a card: its label above it.
ColumnLayout {
    id: field
    property string label
    default property alias content: row.data
    Layout.fillWidth: true
    spacing: Look.xs
    Words { text: field.label; font.weight: Font.DemiBold }
    RowLayout { id: row; Layout.fillWidth: true; spacing: Look.s }
}
