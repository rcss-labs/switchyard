import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Multi-line text field with a fixed number of visible rows. Works inside FormLayout, which ignores the
/// preferred height of a bare TextArea and leaves a gap or overlaps the next row.
QQC2.ScrollView {
    id: block
    property alias text: area.text
    property alias readOnly: area.readOnly
    property alias placeholderText: area.placeholderText
    property alias wrapMode: area.wrapMode
    property alias monospace: area.font.family
    property int rows: 4
    readonly property alias area: area
    implicitWidth: Kirigami.Units.gridUnit * 20
    implicitHeight: Math.round(area.font.pixelSize * 1.5 * rows) + Kirigami.Units.largeSpacing * 2
    Layout.minimumHeight: implicitHeight
    Layout.preferredHeight: implicitHeight
    QQC2.TextArea { id: area; wrapMode: TextEdit.Wrap }
}
