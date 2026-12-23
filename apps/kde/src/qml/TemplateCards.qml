import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The templates as cards, "Empty" first.
GridLayout {
    id: cards
    property string chosen: ""
    signal picked(string key)
    columns: Math.max(1, Math.floor(width / (Kirigami.Units.gridUnit * 12)))
    columnSpacing: Kirigami.Units.smallSpacing * 2
    rowSpacing: Kirigami.Units.smallSpacing * 2

    Repeater {
        model: [{ key: "", name: "Empty", line: "Start from nothing", color: "" }].concat(app.templates.list)
        QQC2.AbstractButton {
            id: card
            required property var modelData
            readonly property bool chosen: cards.chosen === modelData.key
            objectName: "templateCard_" + modelData.key
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            padding: Kirigami.Units.smallSpacing * 2
            activeFocusOnTab: true
            Accessible.name: modelData.name
            onClicked: cards.picked(modelData.key)
            Keys.onReturnPressed: clicked()
            background: Rectangle {
                radius: Kirigami.Units.cornerRadius
                color: Qt.alpha(Kirigami.Theme.textColor, card.chosen ? 0.09 : card.hovered ? 0.07 : 0.04)
                border.width: card.chosen || card.visualFocus ? 2 : 1
                border.color: card.chosen ? Brand.signalOrange : card.visualFocus ? Kirigami.Theme.focusColor : Qt.alpha(Kirigami.Theme.textColor, 0.12)
            }
            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing * 2
                Rectangle {
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: Kirigami.Units.smallSpacing
                    implicitWidth: Kirigami.Units.gridUnit * 0.55
                    implicitHeight: implicitWidth
                    radius: 2
                    color: Brand.projectColor(card.modelData.color)
                    border.width: card.modelData.color ? 0 : 1
                    border.color: Kirigami.Theme.disabledTextColor
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: card.modelData.name; font.bold: true; elide: Text.ElideRight }
                    QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: card.modelData.line; elide: Text.ElideRight; font: Kirigami.Theme.smallFont; opacity: 0.65 }
                }
            }
        }
    }
}
