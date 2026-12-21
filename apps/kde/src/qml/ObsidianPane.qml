import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "Obsidian export"
    admin: true
    function load() { dir.text = app.settings.obsidian_export_dir || "" }
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }
    onSaveRequested: saveSettings({ obsidian_export_dir: dir.text })
    QQC2.Label { text: "Notes are written as Markdown with frontmatter into this folder, for example Second Brain/Switchyard Logs."; wrapMode: Text.Wrap; Layout.fillWidth: true; opacity: 0.75 }
    RowLayout {
        Layout.fillWidth: true
        QQC2.TextField { id: dir; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "Not set: export is unavailable" }
        QQC2.Button { text: "Browse..."; icon.name: "document-open-folder"; onClicked: chooser.open() }
    }
    FolderDialog { id: chooser; onAccepted: dir.text = selectedFolder.toString().replace("file://", "") }
}
