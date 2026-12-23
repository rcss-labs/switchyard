import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "Finish defaults"
    function fill(settings) {
        const d = settings.finish_defaults || {}
        pr.checked = d.open_draft_pr !== false
        comment.checked = d.comment_back !== false
        worktree.checked = d.remove_worktree !== false
        obsidian.checked = d.export_to_obsidian === true
    }
    function collect() {
        return { finish_defaults: { open_draft_pr: pr.checked, comment_back: comment.checked, remove_worktree: worktree.checked, export_to_obsidian: obsidian.checked } }
    }
    function load() { keepingEdits(fill, collect) }
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }
    onSaveRequested: saveSettings(collect())
    QQC2.Label { text: "What happens when an agent finishes. Each step can be changed per agent in the Finish dialog."; wrapMode: Text.Wrap; Layout.fillWidth: true; opacity: 0.75 }
    QQC2.CheckBox { id: pr; objectName: "finishPr"; text: "Open a draft pull request linked to the source" }
    QQC2.CheckBox { id: comment; text: "Comment on the ticket or thread with a summary and PR link (tagged via Switchyard)" }
    QQC2.CheckBox { id: worktree; text: "Remove the worktree" }
    QQC2.CheckBox { id: obsidian; text: "Export plan, decisions and summary to Obsidian" }
}
