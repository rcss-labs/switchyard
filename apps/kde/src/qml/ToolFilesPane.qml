import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import QtQuick.Templates as T

/// The global files of Claude Code and Codex, viewed and edited in place (tool_files.*).
Item {
    id: pane
    objectName: "toolFilesPane"
    readonly property var files: app.toolFiles
    readonly property bool narrow: width < Look.size(792)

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

    EmptyNote {
        objectName: "filesMessage"
        anchors.centerIn: parent
        width: Math.min(560, parent.width - Look.xl * 2)
        visible: pane.files.state !== "ready"
        iconName: pane.files.state === "unsupported" ? "dialog-information" : pane.files.state === "error" ? "dialog-error" : "document-edit"
        title: pane.files.state === "unsupported" ? "This Switchyard Core cannot open the global files"
            : pane.files.state === "error" ? "Could not load the global files" : "Loading the global files"
        text: app.plainText(pane.files.state === "ready" || pane.files.state === "loading" ? "" : pane.files.error)
        ActionButton { visible: pane.files.state === "error"; text: "Try again"; icon.name: "view-refresh"; onClicked: pane.files.refresh() }
    }

    RowLayout {
        anchors.fill: parent
        visible: pane.files.state === "ready"
        spacing: 0

        ListView {
            id: list
            objectName: "toolFileList"
            Layout.preferredWidth: Math.max(Look.size(240), Math.min(Look.size(360), pane.width * 0.32))
            Layout.fillHeight: true
            clip: true
            model: pane.files.files
            section.property: "group"
            Layout.leftMargin: Look.m
            bottomMargin: Look.m
            boundsBehavior: Flickable.StopAtBounds
            section.delegate: Words {
                required property string section
                text: section
                small: true
                quiet: true
                font.weight: Font.DemiBold
                leftPadding: Look.m
                topPadding: Look.l
                bottomPadding: Look.xs
            }
            QQC2.ScrollBar.vertical: ThinBar {}
            delegate: T.ItemDelegate {
                id: row
                required property var modelData
                width: ListView.view.width - Look.m
                implicitHeight: implicitContentHeight + Look.s * 2
                leftPadding: Look.m; rightPadding: Look.m; topPadding: Look.s; bottomPadding: Look.s
                hoverEnabled: true
                background: Rectangle { radius: Look.radius; color: row.highlighted ? Look.pick : row.hovered ? Look.hover : "transparent"; border.width: row.visualFocus ? 2 : 0; border.color: Look.focus }
                highlighted: pane.files.selectedId === modelData.id
                onClicked: pane.files.requestSelect(modelData.id)
                Accessible.name: modelData.name + ", " + modelData.agentLabel + (modelData.unsaved ? ", not saved" : "")
                contentItem: ColumnLayout {
                    spacing: 0
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Look.s
                        Words { text: row.modelData.name; font.weight: Font.DemiBold; Layout.fillWidth: true; Layout.minimumWidth: 0 }
                        Rectangle {
                            objectName: "unsavedMark"
                            visible: row.modelData.unsaved
                            implicitWidth: Look.s; implicitHeight: implicitWidth; radius: width / 2
                            color: Brand.signalOrange
                            Accessible.name: "Not saved"
                        }
                        Pill { text: row.modelData.agentLabel }
                    }
                    Words {
                        Layout.fillWidth: true
                        text: row.modelData.problem !== "" ? row.modelData.problem : row.modelData.path
                        elide: Text.ElideMiddle
                        font.family: row.modelData.problem !== "" ? Application.font.family : "monospace"
                        small: true
                        color: row.modelData.problem !== "" ? Look.toneInk("bad") : Look.quiet
                    }
                }
            }
        }
        Rectangle { Layout.fillHeight: true; implicitWidth: 1; color: Look.line }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 1
            Layout.minimumWidth: 0
            spacing: 0
            visible: pane.files.selectedId !== ""

            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Look.l
                Layout.rightMargin: Look.xl
                spacing: Look.s
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: 0
                    RowLayout {
                        spacing: Look.s
                        Words { text: pane.files.selected.name || ""; font.pixelSize: Look.size(15); font.weight: Font.DemiBold }
                        Rectangle {
                            visible: pane.files.dirty
                            implicitWidth: Look.s; implicitHeight: implicitWidth; radius: width / 2
                            color: Brand.signalOrange
                        }
                        Words { visible: pane.files.dirty; text: "Not saved"; small: true; quiet: true }
                    }
                    Words { text: pane.files.selected.description || ""; small: true; quiet: true; Layout.fillWidth: true; Layout.minimumWidth: 0 }
                }
                ActionButton {
                    objectName: "revertButton"
                    text: "Revert"
                    icon.name: "document-revert"
                    enabled: pane.files.dirty && !pane.files.saving
                    onClicked: pane.files.revert()
                }
                ActionButton {
                    kind: "primary"
                    objectName: "saveFileButton"
                    text: pane.files.saving ? "Saving..." : "Save"
                    icon.name: "document-save"
                    enabled: pane.files.dirty && !pane.files.saving
                    onClicked: pane.files.save()
                }
            }
            Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }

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
