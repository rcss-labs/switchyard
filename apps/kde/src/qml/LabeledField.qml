import QtQuick
import QtQuick.Layouts

/// A field of a sheet, with its name above it.
ColumnLayout {
    id: field
    property string label
    default property alias content: field.data
    Layout.fillWidth: true
    spacing: Look.xs
    Words { visible: text !== ""; text: field.label; font.weight: Font.Medium }
}
