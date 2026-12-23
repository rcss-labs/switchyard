import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings > Templates: the list and the editor of the chosen one.
RowLayout {
    id: pane
    readonly property var templates: app.templates
    readonly property string selection: templates.selection
    readonly property bool has: templates.revision >= 0 && templates.get(selection).name !== undefined
    spacing: Kirigami.Units.largeSpacing

    ColumnLayout {
        Layout.alignment: Qt.AlignTop
        Layout.preferredWidth: Kirigami.Units.gridUnit * 15
        Layout.maximumWidth: Kirigami.Units.gridUnit * 15
        Layout.topMargin: Kirigami.Units.largeSpacing
        spacing: 2
        QQC2.Label {
            visible: !pane.templates.supported
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "Switchyard Core is older than this app and has no templates yet. Update it."
        }
        Repeater {
            id: rows
            model: pane.templates.rows
            QQC2.ItemDelegate {
                id: row
                required property var modelData
                required property int index
                readonly property bool saved: modelData.key.indexOf("new-") !== 0
                objectName: "templateRow_" + modelData.key
                Layout.fillWidth: true
                highlighted: pane.selection === modelData.key
                onClicked: pane.templates.select(modelData.key)
                Accessible.name: modelData.name || "New template"
                Keys.onPressed: (event) => {
                    if (!(event.modifiers & Qt.AltModifier) || !row.saved) return
                    if (event.key === Qt.Key_Up) { pane.templates.move(index, index - 1); event.accepted = true }
                    if (event.key === Qt.Key_Down) { pane.templates.move(index, index + 1); event.accepted = true }
                }
                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing * 2
                    Rectangle { implicitWidth: Kirigami.Units.gridUnit * 0.55; implicitHeight: implicitWidth; radius: 2; color: Brand.projectColor(row.modelData.color) }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: row.modelData.name || "New template"; elide: Text.ElideRight; color: row.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor }
                        QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: row.modelData.line; elide: Text.ElideRight; font: Kirigami.Theme.smallFont; opacity: 0.65; color: row.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor }
                    }
                    Rectangle { visible: row.modelData.unsaved; implicitWidth: Kirigami.Units.smallSpacing * 1.6; implicitHeight: implicitWidth; radius: width / 2; color: Brand.signalOrange }
                    // Drag to sort; Alt+Up and Alt+Down do the same.
                    Kirigami.Icon {
                        visible: row.saved
                        source: "handle-sort"
                        implicitWidth: Kirigami.Units.iconSizes.small
                        implicitHeight: implicitWidth
                        opacity: 0.5
                        MouseArea {
                            id: grip
                            objectName: "templateGrip_" + row.modelData.key
                            anchors.fill: parent
                            anchors.margins: -Kirigami.Units.smallSpacing
                            cursorShape: Qt.SizeVerCursor
                            preventStealing: true
                            property real from: 0
                            onPressed: (mouse) => from = mapToItem(pane, mouse.x, mouse.y).y
                            onReleased: (mouse) => {
                                const by = Math.round((mapToItem(pane, mouse.x, mouse.y).y - from) / row.height)
                                if (by !== 0) pane.templates.move(row.index, row.index + by)
                            }
                        }
                    }
                }
            }
        }
        RowLayout {
            visible: pane.templates.deletedName !== ""
            Layout.fillWidth: true
            QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; elide: Text.ElideRight; text: "Deleted \u201c" + pane.templates.deletedName + "\u201d" }
            QQC2.Button { objectName: "templateUndo"; text: "Undo"; onClicked: pane.templates.undoDelete() }
        }
        RowLayout {
            visible: pane.templates.report !== ""
            Layout.fillWidth: true
            QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; wrapMode: Text.Wrap; font: Kirigami.Theme.smallFont; text: pane.templates.report }
            QQC2.ToolButton { icon.name: "dialog-close"; text: "Close"; display: QQC2.AbstractButton.IconOnly; onClicked: pane.templates.dismissReport() }
        }
        Flow {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            enabled: pane.templates.supported
            QQC2.Button { objectName: "templateAdd"; text: "Add"; icon.name: "list-add"; onClicked: pane.templates.add() }
            QQC2.Button { objectName: "templateDuplicate"; text: "Duplicate"; icon.name: "edit-copy"; enabled: pane.has; onClicked: pane.templates.duplicate(pane.selection) }
            QQC2.Button { objectName: "templateDelete"; text: "Delete"; icon.name: "edit-delete"; enabled: pane.has; onClicked: pane.templates.remove(pane.selection) }
            QQC2.Button { text: "Import\u2026"; icon.name: "document-import"; onClicked: importDialog.open() }
            QQC2.Button { text: "Export\u2026"; icon.name: "document-export"; enabled: pane.templates.list.length > 0; onClicked: exportDialog.open() }
        }
    }
    Kirigami.Separator { Layout.fillHeight: true }
    ColumnLayout {
        Layout.fillWidth: true
        Layout.alignment: Qt.AlignTop
        Layout.topMargin: Kirigami.Units.largeSpacing
        Layout.bottomMargin: Kirigami.Units.largeSpacing
        visible: pane.has
        spacing: Kirigami.Units.largeSpacing
        TemplateEditor {
            Layout.fillWidth: true
            key: pane.selection
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: pane.templates.problem !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText(pane.templates.problem)
        }
        RowLayout {
            Layout.alignment: Qt.AlignRight
            readonly property bool unsaved: pane.templates.revision >= 0 && pane.templates.isUnsaved(pane.selection)
            QQC2.Button { objectName: "templateRevert"; text: "Revert"; enabled: parent.unsaved; onClicked: pane.templates.revert(pane.selection) }
            PrimaryButton { objectName: "templateSave"; text: "Save"; enabled: parent.unsaved; onClicked: pane.templates.save(pane.selection) }
        }
    }

    FileDialog { id: importDialog; title: "Import templates"; nameFilters: ["JSON files (*.json)"]; onAccepted: pane.templates.importFile(selectedFile) }
    FileDialog { id: exportDialog; title: "Export templates"; fileMode: FileDialog.SaveFile; defaultSuffix: "json"; nameFilters: ["JSON files (*.json)"]; onAccepted: pane.templates.exportFile(selectedFile) }
}
