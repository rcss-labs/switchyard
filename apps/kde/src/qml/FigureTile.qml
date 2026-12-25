import QtQuick
import QtQuick.Layouts

/// One headline figure: a label, the value, and a note. A value Core does not report reads "Not available".
Panel {
    id: tile
    property string label
    property string value
    property string note
    Accessible.role: Accessible.StaticText
    Accessible.name: label + ": " + value + (note !== "" ? ", " + note : "")
    Words { text: tile.label; quiet: true; Layout.fillWidth: true }
    Words {
        text: tile.value
        Layout.fillWidth: true
        font.pixelSize: Look.size(22)
        font.weight: Font.DemiBold
        opacity: value === "Not available" ? 0.6 : 1
    }
    Words { text: tile.note; small: true; quiet: true; Layout.fillWidth: true }
}
