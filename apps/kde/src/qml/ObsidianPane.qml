import QtQuick
import QtQuick.Layouts

SettingsPane {
    id: pane
    title: "Obsidian export"
    saveName: "obsidianSave"
    draftFrom: (settings) => ({ obsidian_export_dir: settings.obsidian_export_dir || "" })
    fill: (draft) => { if (dir.text !== draft.obsidian_export_dir) dir.text = draft.obsidian_export_dir }
    collect: () => ({ obsidian_export_dir: dir.text })
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }

    Card {
        title: "Obsidian export"
        note: "Notes are written as Markdown with frontmatter into this folder, for example Second Brain/Switchyard Logs."
        SettingRow {
            label: "Folder"
            below: true
            EntryField { id: dir; objectName: "obsidianDir"; Layout.fillWidth: true; mono: true; placeholderText: "Not set: export is unavailable"; Accessible.name: "Obsidian folder" }
            FolderButton { what: "Obsidian folder"; onChosen: (path) => dir.text = path }
        }
    }
}
