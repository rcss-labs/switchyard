import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings > Templates: the list, then the editor of the chosen one. Drafts are kept by app.templates; the bar below
/// saves or reverts the chosen one.
SettingsPane {
    id: pane
    title: "Templates"
    heading: "Templates"
    sub: "Starting points for agents you run often"
    saveName: "templateSave"
    discardName: "templateRevert"
    readonly property var templates: app.templates
    readonly property string selection: templates.selection
    readonly property bool has: templates.revision >= 0 && templates.get(selection).name !== undefined
    dirty: has && templates.revision >= 0 && templates.isUnsaved(selection)
    onSelectionChanged: { error = ""; saving = false }
    onSaveRequested: {
        error = ""
        saving = true
        templates.save(selection)
    }
    onDiscardRequested: templates.revert(selection)
    // Core's answer, either way.
    Connections {
        target: app.templates
        function onChanged() {
            if (!pane.saving) return
            pane.error = pane.templates.problem
            pane.saving = pane.error === "" && pane.templates.isUnsaved(pane.selection)
        }
    }
    actions: ActionButton { objectName: "templateAdd"; kind: "primary"; icon.name: "list-add"; text: "New template"; enabled: pane.templates.supported; onClicked: pane.templates.add() }

    Words {
        visible: !pane.templates.supported
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: "Switchyard Core is older than this app and has no templates yet. Update it."
    }
    Card {
        visible: rows.count > 0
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
                leftPadding: Look.l
                rightPadding: Look.l
                topPadding: Look.s
                bottomPadding: Look.s
                highlighted: pane.selection === modelData.key
                onClicked: pane.templates.select(modelData.key)
                Accessible.name: (modelData.name || "New template") + (modelData.unsaved ? ", not saved" : "")
                Keys.onPressed: (event) => {
                    if (!(event.modifiers & Qt.AltModifier) || !row.saved) return
                    if (event.key === Qt.Key_Up) { pane.templates.move(index, index - 1); event.accepted = true }
                    if (event.key === Qt.Key_Down) { pane.templates.move(index, index + 1); event.accepted = true }
                }
                background: Rectangle {
                    radius: Look.radius
                    color: row.highlighted ? Look.pick : row.hovered ? Look.hover : "transparent"
                    border.width: row.visualFocus ? 2 : 0
                    border.color: Look.focus
                }
                contentItem: RowLayout {
                    spacing: Look.m
                    Rectangle { implicitWidth: Look.size(10); implicitHeight: implicitWidth; radius: 2; color: Brand.projectColor(row.modelData.color) }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Words { Layout.fillWidth: true; text: row.modelData.name || "New template"; font.weight: Font.Medium }
                        Words { Layout.fillWidth: true; text: row.modelData.line; small: true; quiet: true }
                    }
                    Rectangle { visible: row.modelData.unsaved; implicitWidth: Look.s; implicitHeight: implicitWidth; radius: width / 2; color: Brand.signalOrange }
                    // Drag to sort; Alt+Up and Alt+Down do the same.
                    Glyph {
                        visible: row.saved
                        source: "handle-sort"
                        size: 16
                        MouseArea {
                            id: grip
                            objectName: "templateGrip_" + row.modelData.key
                            anchors.fill: parent
                            anchors.margins: -Look.s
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
    }
    EmptyNote { visible: pane.templates.supported && rows.count === 0; Layout.fillWidth: true; title: "No templates yet" }
    RowLayout {
        visible: pane.templates.deletedName !== ""
        Layout.fillWidth: true
        spacing: Look.s
        Words { Layout.fillWidth: true; text: "Deleted \u201c" + pane.templates.deletedName + "\u201d" }
        ActionButton { objectName: "templateUndo"; text: "Undo"; onClicked: pane.templates.undoDelete() }
    }
    RowLayout {
        visible: pane.templates.report !== ""
        Layout.fillWidth: true
        spacing: Look.s
        Words { Layout.fillWidth: true; wrapMode: Text.Wrap; text: pane.templates.report }
        ActionButton { kind: "ghost"; icon.name: "dialog-close"; tip: "Close"; onClicked: pane.templates.dismissReport() }
    }
    Flow {
        Layout.fillWidth: true
        Layout.topMargin: -Look.s
        spacing: Look.s
        enabled: pane.templates.supported
        ActionButton { objectName: "templateDuplicate"; text: "Duplicate"; icon.name: "edit-copy"; enabled: pane.has; onClicked: pane.templates.duplicate(pane.selection) }
        ActionButton { objectName: "templateDelete"; text: "Delete"; icon.name: "edit-delete"; enabled: pane.has; onClicked: pane.templates.remove(pane.selection) }
        ActionButton { text: "Import\u2026"; icon.name: "document-import"; onClicked: importDialog.open() }
        ActionButton { text: "Export\u2026"; icon.name: "document-export"; enabled: pane.templates.list.length > 0; onClicked: exportDialog.open() }
    }
    Card {
        visible: pane.has
        title: "Template"
        TemplateEditor {
            Layout.fillWidth: true
            Layout.margins: Look.l
            key: pane.selection
        }
    }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: pane.templates.problem !== ""
        type: Kirigami.MessageType.Error
        text: app.plainText(pane.templates.problem)
    }

    FileDialog { id: importDialog; title: "Import templates"; nameFilters: ["JSON files (*.json)"]; onAccepted: pane.templates.importFile(selectedFile) }
    FileDialog { id: exportDialog; title: "Export templates"; fileMode: FileDialog.SaveFile; defaultSuffix: "json"; nameFilters: ["JSON files (*.json)"]; onAccepted: pane.templates.exportFile(selectedFile) }
}
