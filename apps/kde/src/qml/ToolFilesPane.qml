import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The global files of Claude Code and Codex, viewed and edited in place (tool_files.*). Saving uses the admin unlock.
Item {
    id: pane
    objectName: "toolFilesPane"
    readonly property var files: app.toolFiles
    readonly property bool narrow: width < Kirigami.Units.gridUnit * 44

    // The editor shows the text the way an editor keeps it (one kind of line end, ordinary spaces); only what the
    // owner types is applied to the file's text, so opening and saving never change what was not edited.
    function sync() { if (editor.text !== files.viewText) editor.text = files.viewText }
    Connections {
        target: pane.files
        function onTextChanged() { pane.sync() }
        function onSelectedChanged() { pane.sync() }
    }
    onVisibleChanged: if (visible && files.state !== "ready") files.refresh()
    Component.onCompleted: if (visible) files.refresh()
    Connections {
        target: app
        function onConnectionStateChanged() { if (pane.visible && app.connectionState === "connected") pane.files.refresh() }
    }
    // Choosing another file with unsaved edits asks first.
    Connections {
        target: pane.files
        function onPendingChanged() { if (pane.files.pendingSelect !== "") ask.open() }
        function onSaveFinished(ok) { if (!ok && ask.opened) ask.busy = false }
    }

    Kirigami.PlaceholderMessage {
        objectName: "filesMessage"
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 4
        visible: pane.files.state !== "ready"
        icon.name: pane.files.state === "unsupported" ? "dialog-information" : pane.files.state === "error" ? "dialog-error" : "document-edit"
        text: pane.files.state === "unsupported" ? "This Switchyard Core cannot open the global files"
            : pane.files.state === "error" ? "Could not load the global files" : "Loading the global files"
        explanation: app.plainText(pane.files.state === "ready" || pane.files.state === "loading" ? "" : pane.files.error)
        helpfulAction: pane.files.state === "error" ? retry : null
        Kirigami.Action { id: retry; text: "Try again"; icon.name: "view-refresh"; onTriggered: pane.files.refresh() }
    }

    RowLayout {
        anchors.fill: parent
        visible: pane.files.state === "ready"
        spacing: 0

        ListView {
            id: list
            objectName: "toolFileList"
            Layout.preferredWidth: Math.max(Kirigami.Units.gridUnit * 14, Math.min(Kirigami.Units.gridUnit * 22, pane.width * 0.32))
            Layout.fillHeight: true
            clip: true
            model: pane.files.files
            section.property: "group"
            section.delegate: QQC2.Label {
                textFormat: Text.PlainText
                required property string section
                text: section
                font.bold: true
                leftPadding: Kirigami.Units.largeSpacing
                topPadding: Kirigami.Units.largeSpacing
                bottomPadding: Kirigami.Units.smallSpacing
                opacity: 0.8
            }
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            delegate: QQC2.ItemDelegate {
                id: row
                required property var modelData
                width: ListView.view.width
                highlighted: pane.files.selectedId === modelData.id
                font: Kirigami.Theme.defaultFont
                onClicked: pane.files.requestSelect(modelData.id)
                Accessible.name: modelData.name + ", " + modelData.agentLabel + (modelData.unsaved ? ", not saved" : "")
                contentItem: ColumnLayout {
                    spacing: 0
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Label { textFormat: Text.PlainText; text: row.modelData.name; font.bold: true; elide: Text.ElideRight; Layout.fillWidth: true; Layout.minimumWidth: 0 }
                        Rectangle {
                            objectName: "unsavedMark"
                            visible: row.modelData.unsaved
                            implicitWidth: Kirigami.Units.smallSpacing * 1.6; implicitHeight: implicitWidth; radius: width / 2
                            color: Brand.signalOrange
                            Accessible.name: "Not saved"
                        }
                        Chip { text: row.modelData.agentLabel }
                    }
                    QQC2.Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: row.modelData.problem !== "" ? row.modelData.problem : row.modelData.path
                        elide: Text.ElideMiddle
                        font.family: row.modelData.problem !== "" ? Kirigami.Theme.smallFont.family : "monospace"
                        font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.85
                        color: row.modelData.problem !== "" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                        opacity: row.modelData.problem !== "" ? 1 : 0.7
                    }
                }
            }
        }
        Kirigami.Separator { Layout.fillHeight: true }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 1
            Layout.minimumWidth: 0
            spacing: 0
            visible: pane.files.selectedId !== ""

            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.largeSpacing
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: 0
                    RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        Kirigami.Heading { textFormat: Text.PlainText; level: 4; text: pane.files.selected.name || ""; font.bold: true }
                        Rectangle {
                            visible: pane.files.dirty
                            implicitWidth: Kirigami.Units.smallSpacing * 1.6; implicitHeight: implicitWidth; radius: width / 2
                            color: Brand.signalOrange
                        }
                        QQC2.Label { visible: pane.files.dirty; text: "Not saved"; font: Kirigami.Theme.smallFont; opacity: 0.8 }
                    }
                    QQC2.Label { textFormat: Text.PlainText; text: pane.files.selected.description || ""; font: Kirigami.Theme.smallFont; opacity: 0.7; elide: Text.ElideRight; Layout.fillWidth: true; Layout.minimumWidth: 0 }
                }
                QQC2.Button {
                    objectName: "revertButton"
                    text: "Revert"
                    icon.name: "document-revert"
                    enabled: pane.files.dirty && !pane.files.saving
                    onClicked: pane.files.revert()
                }
                PrimaryButton {
                    objectName: "saveFileButton"
                    text: pane.files.saving ? "Saving..." : "Save"
                    icon.name: "document-save"
                    enabled: pane.files.dirty && !pane.files.saving
                    onClicked: pane.files.save()
                }
            }
            Kirigami.Separator { Layout.fillWidth: true }

            Kirigami.InlineMessage {
                objectName: "conflictMessage"
                Layout.fillWidth: true
                visible: pane.files.conflict
                type: Kirigami.MessageType.Warning
                text: "This file was changed somewhere else after you opened it, so nothing was saved. Reload shows the file as it is now and drops your edit. Keep editing leaves your edit as it is."
                actions: [
                    Kirigami.Action { text: "Reload"; icon.name: "view-refresh"; onTriggered: pane.files.reload() },
                    Kirigami.Action { text: "Keep editing"; icon.name: "document-edit"; onTriggered: pane.files.keepEditing() }
                ]
            }
            Kirigami.InlineMessage {
                objectName: "saveErrorMessage"
                Layout.fillWidth: true
                visible: pane.files.saveError !== ""
                type: Kirigami.MessageType.Error
                text: app.plainText(pane.files.saveError)
            }
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: pane.files.savedMessage !== ""
                type: Kirigami.MessageType.Positive
                text: app.plainText(pane.files.savedMessage)
            }
            Kirigami.InlineMessage {
                objectName: "fileProblem"
                Layout.fillWidth: true
                visible: (pane.files.selected.problem || "") !== ""
                type: Kirigami.MessageType.Warning
                text: app.plainText(pane.files.selected.problem || "")
            }
            Kirigami.InlineMessage {
                objectName: "fileGoneMessage"
                Layout.fillWidth: true
                visible: pane.files.goneNotice !== ""
                type: Kirigami.MessageType.Warning
                text: pane.files.goneNotice
            }
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: pane.files.editable && pane.files.selected.exists === false
                type: Kirigami.MessageType.Information
                text: "This file does not exist yet. Saving creates it."
            }

            QQC2.ScrollView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 1
                Layout.minimumWidth: 0
                QQC2.TextArea {
                    id: editor
                    objectName: "fileEditor"
                    font.family: "monospace"
                    wrapMode: TextEdit.NoWrap
                    readOnly: !pane.files.editable
                    selectByMouse: true
                    // Typing breaks a text binding, so the editor follows the controller through sync() instead.
                    onTextChanged: pane.files.editFromView(text)
                    Component.onCompleted: pane.sync()
                    placeholderText: pane.files.loadingFile ? "Loading..." : ""
                    Accessible.name: "Contents of " + (pane.files.selected.name || "the file")
                }
            }
        }
    }

    UnsavedDialog {
        id: ask
        fileName: pane.files.dirtyName
        onSaveRequested: { busy = true; pane.files.resolvePending("save") }
        onDiscardRequested: pane.files.resolvePending("discard")
        onCancelled: pane.files.resolvePending("cancel")
        Connections {
            target: pane.files
            function onPendingChanged() { if (pane.files.pendingSelect === "" && ask.opened) { ask.busy = false; ask.finish() } }
            function onMessageChanged() { if (ask.opened && pane.files.saveError !== "") { ask.busy = false; ask.error = pane.files.saveError } }
        }
    }
}
