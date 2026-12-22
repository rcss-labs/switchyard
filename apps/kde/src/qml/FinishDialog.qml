import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Finish steps, each optional, defaulting to the admin settings (design 6.4).
SyDialog {
    id: dialog
    property var agent: ({})
    property bool busy: false
    property var warnings: []
    title: "Finish agent"
    onOpened: {
        const d = (app.settings.finish_defaults || {})
        pr.checked = d.open_draft_pr !== false && !agent.notYetReason
        comment.checked = d.comment_back !== false && !!agent.sourceItemId
        worktree.checked = d.remove_worktree !== false && agent.workspaceKind === "worktree"
        obsidian.checked = d.export_to_obsidian === true
        error.text = ""; warnings = []
    }
    ColumnLayout {
        spacing: Kirigami.Units.smallSpacing
        QQC2.Label { textFormat: Text.PlainText; text: "Choose what happens when \"" + (dialog.agent.name || "") + "\" finishes."; wrapMode: Text.Wrap; Layout.fillWidth: true }
        QQC2.CheckBox { id: pr; objectName: "draftPrBox"; text: "Open a draft pull request linked to the source"; enabled: dialog.agent.workspaceKind === "worktree" && !dialog.agent.notYetReason }
        QQC2.Label { objectName: "draftPrNotYet"; textFormat: Text.PlainText; visible: !!dialog.agent.notYetReason; text: dialog.agent.notYetReason || ""; opacity: 0.7; font: Kirigami.Theme.smallFont; Layout.fillWidth: true; wrapMode: Text.Wrap }
        QQC2.CheckBox { id: comment; text: "Comment on the ticket or thread with a summary and PR link"; enabled: !!dialog.agent.sourceItemId }
        QQC2.CheckBox { id: worktree; text: "Remove the worktree"; enabled: dialog.agent.workspaceKind === "worktree" }
        QQC2.CheckBox { id: obsidian; text: "Export plan, decisions and summary to Obsidian" }
        QQC2.Label { visible: !dialog.agent.sourceItemId; text: "Comment-back needs a source. Use Link to ticket... first."; opacity: 0.7; Layout.fillWidth: true; wrapMode: Text.Wrap }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: dialog.warnings.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText(dialog.warnings.join("\n"))
        }
        DialogButtons {
            acceptText: dialog.warnings.length > 0 ? "Close" : "Finish"
            busy: dialog.busy
            onRejected: dialog.close()
            onAccepted: {
                if (dialog.warnings.length > 0) { dialog.close(); return }
                dialog.busy = true
                app.call("sessions.finish", { id: dialog.agent.id, steps: {
                    open_draft_pr: pr.checked, comment_back: comment.checked,
                    remove_worktree: worktree.checked, export_to_obsidian: obsidian.checked } },
                    function(ok, r, m) {
                        dialog.busy = false
                        if (!ok) { error.text = m; return }
                        if (r.warnings && r.warnings.length > 0) dialog.warnings = r.warnings; else dialog.close()
                    })
            }
        }
    }
}
