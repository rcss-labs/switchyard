import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "Obsidian export"
    function collect() { return { obsidian_export_dir: dir.text } }
    function load() { keepingEdits(settings => dir.text = settings.obsidian_export_dir || "", collect) }
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }
    onSaveRequested: saveSettings(collect())
    QQC2.Label { text: "Notes are written as Markdown with frontmatter into this folder, for example Second Brain/Switchyard Logs."; wrapMode: Text.Wrap; Layout.fillWidth: true; opacity: 0.75 }
    RowLayout {
        Layout.fillWidth: true
        QQC2.TextField { id: dir; objectName: "obsidianDir"; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "Not set: export is unavailable" }
        QQC2.Button { text: "Browse..."; icon.name: "document-open-folder"; onClicked: chooser.open() }
    }
    FolderDialog { id: chooser; onAccepted: dir.text = selectedFolder.toString().replace("file://", "") }
}
