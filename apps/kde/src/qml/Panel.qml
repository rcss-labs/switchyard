import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// A titled block of a screen: a quiet card with an optional row of controls at the right of the title.
Rectangle {
    id: panel
    property string title
    property alias trailing: trailingRow.data
    default property alias content: body.data
    property int padding: Kirigami.Units.largeSpacing
    implicitHeight: column.implicitHeight + padding * 2
    implicitWidth: column.implicitWidth + padding * 2
    color: Kirigami.Theme.alternateBackgroundColor
    radius: Kirigami.Units.cornerRadius
    border.width: 1
    border.color: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.12)

    ColumnLayout {
        id: column
        anchors { fill: parent; margins: panel.padding }
        spacing: Kirigami.Units.smallSpacing
        RowLayout {
            Layout.fillWidth: true
            visible: panel.title !== "" || trailingRow.children.length > 0
            Kirigami.Heading { textFormat: Text.PlainText; level: 4; text: panel.title; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
            RowLayout { id: trailingRow; spacing: Kirigami.Units.largeSpacing }
        }
        ColumnLayout { id: body; Layout.fillWidth: true; spacing: Kirigami.Units.smallSpacing }
    }
}
