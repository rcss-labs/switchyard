import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Every copy that would go, with its path. The list is the one of the moment the owner asked; when it no longer
/// holds, the new one is shown before anything can be freed. Return never confirms.
SyDialog {
    id: dialog
    objectName: "copiesConfirm"
    readonly property var c: app.copies.confirmation
    readonly property var rows: c.rows || []
    readonly property bool wanted: !!c.title
    onWantedChanged: wanted ? open() : close()
    onClosed: app.copies.cancel()
    onOpened: cancel.forceActiveFocus()
    title: c.title || ""

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { textFormat: Text.PlainText; text: dialog.c.warning || ""; Layout.fillWidth: true; wrapMode: Text.Wrap }
        QQC2.ScrollView {
            id: scroll
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(list.implicitHeight, Kirigami.Units.gridUnit * 16)
            contentWidth: availableWidth
            clip: true
            ColumnLayout {
                id: list
                width: scroll.availableWidth
                spacing: Kirigami.Units.largeSpacing
                Repeater {
                    model: dialog.rows.length
                    RowLayout {
                        id: line
                        required property int index
                        readonly property var copy: dialog.rows[index] || ({})
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.largeSpacing
                        opacity: copy.ticked ? 1 : 0.5
                        QQC2.CheckBox {
                            objectName: "confirmTick_" + (line.copy.id || "")
                            visible: !dialog.c.single
                            Layout.alignment: Qt.AlignTop
                            checked: !!line.copy.ticked
                            Accessible.name: line.copy.label || ""
                            // The model holds what is ticked; a click must not break the binding.
                            nextCheckState: () => checkState
                            onClicked: app.copies.toggle(line.copy.id)
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            QQC2.Label { textFormat: Text.PlainText; text: line.copy.label || ""; font.bold: true; Layout.fillWidth: true; elide: Text.ElideMiddle }
                            QQC2.Label { objectName: "confirmPath_" + (line.copy.id || ""); textFormat: Text.PlainText; text: line.copy.path || ""; font.family: "monospace"; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere; opacity: 0.8 }
                            QQC2.Label { textFormat: Text.PlainText; visible: !!line.copy.scratch; text: "A scratch folder: it cannot be brought back"; color: Kirigami.Theme.neutralTextColor }
                            QQC2.Label { textFormat: Text.PlainText; visible: !!line.copy.finishesAgent; text: "Its agent will be finished"; color: Kirigami.Theme.neutralTextColor }
                        }
                        QQC2.Label { textFormat: Text.PlainText; text: line.copy.size || ""; Layout.alignment: Qt.AlignTop; Layout.rightMargin: Kirigami.Units.largeSpacing }
                    }
                }
            }
        }
        QQC2.Label { textFormat: Text.PlainText; visible: text !== ""; text: dialog.c.finishing || ""; font.bold: true }
        RowLayout {
            visible: !!dialog.c.changed
            Layout.fillWidth: true
            QQC2.Label { textFormat: Text.PlainText; text: "The list changed while you were looking."; color: Kirigami.Theme.neutralTextColor; Layout.fillWidth: true; wrapMode: Text.Wrap }
            QQC2.Button { objectName: "copiesNewList"; text: "Show the new list"; onClicked: app.copies.showNewList() }
        }
        RowLayout {
            Layout.fillWidth: true
            Item { Layout.fillWidth: true }
            QQC2.Button { id: cancel; objectName: "copiesConfirmCancel"; text: "Cancel"; onClicked: dialog.close() }
            PrimaryButton {
                objectName: "copiesConfirmFree"
                fill: "#DA4453"
                text: dialog.c.button || "Free"
                enabled: !!dialog.c.canFree && app.connectionState === "connected"
                onClicked: app.copies.confirm()
                // Folders are deleted by a click or by Space on this button, never by Return or another key.
                Keys.onReturnPressed: {}
                Keys.onEnterPressed: {}
                Keys.onSelectPressed: {}
            }
        }
    }
}
