import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// The templates as cards, "Empty" first.
GridLayout {
    id: cards
    property string chosen: ""
    signal picked(string key)
    columns: Math.max(1, Math.floor(width / Look.size(180)))
    columnSpacing: Look.s
    rowSpacing: Look.s

    Repeater {
        model: [{ key: "", name: "Empty", line: "Start from nothing", color: "" }].concat(app.templates.list)
        QQC2.AbstractButton {
            id: card
            required property var modelData
            readonly property bool chosen: cards.chosen === modelData.key
            objectName: "templateCard_" + modelData.key
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            padding: Look.m
            activeFocusOnTab: true
            Accessible.name: modelData.name
            onClicked: cards.picked(modelData.key)
            Keys.onReturnPressed: clicked()
            background: Rectangle {
                radius: Look.radius
                color: card.chosen ? Look.pick : card.hovered ? Look.hover : Look.card
                border.width: card.chosen || card.visualFocus ? 2 : 1
                border.color: card.chosen ? Brand.signalOrange : card.visualFocus ? Look.focus : Look.line
            }
            contentItem: RowLayout {
                spacing: Look.s
                Rectangle {
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: Look.xs
                    implicitWidth: Look.size(10)
                    implicitHeight: implicitWidth
                    radius: 2
                    color: Brand.projectColor(card.modelData.color)
                    border.width: card.modelData.color ? 0 : 1
                    border.color: Look.edge
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Words { Layout.fillWidth: true; text: card.modelData.name; font.weight: Font.DemiBold }
                    Words { Layout.fillWidth: true; text: card.modelData.line; small: true; quiet: true }
                }
            }
        }
    }
}
