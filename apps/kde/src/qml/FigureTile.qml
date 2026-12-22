import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One headline figure: a label, the value, and a note. A value Core does not report reads "Not available".
Panel {
    id: tile
    property string label
    property string value
    property string note
    Accessible.role: Accessible.StaticText
    Accessible.name: label + ": " + value + (note !== "" ? ", " + note : "")
    QQC2.Label { textFormat: Text.PlainText; text: tile.label; opacity: 0.8; Layout.fillWidth: true; elide: Text.ElideRight }
    QQC2.Label {
        textFormat: Text.PlainText
        text: tile.value
        Layout.fillWidth: true
        elide: Text.ElideRight
        font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.6
        font.weight: Font.DemiBold
        opacity: value === "Not available" ? 0.6 : 1
    }
    QQC2.Label { textFormat: Text.PlainText; text: tile.note; font: Kirigami.Theme.smallFont; opacity: 0.7; Layout.fillWidth: true; elide: Text.ElideRight; wrapMode: Text.NoWrap }
}
