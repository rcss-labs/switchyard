import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Finish steps, each optional, defaulting to the finish settings (design 6.4).
SyDialog {
    id: dialog
    objectName: "finishDialog"
    property var agent: ({})
    property bool busy: false
    property var warnings: []
    /// A run in Yumdrake and an AWS item take no comment.
    readonly property bool commentable: !!agent.sourceItemId && agent.sourceKind !== "yumdrake" && agent.sourceKind !== "aws"
    title: "Finish agent"
    onOpened: {
        const d = (app.settings.finish_defaults || {})
        pr.checked = d.open_draft_pr !== false && agent.workspaceKind === "worktree"
        comment.checked = d.comment_back !== false && dialog.commentable
        worktree.checked = d.remove_worktree !== false && agent.workspaceKind === "worktree"
        obsidian.checked = d.export_to_obsidian === true
        buttons.error = ""; warnings = []
    }
    ColumnLayout {
        spacing: Look.s
        QQC2.Label { textFormat: Text.PlainText; text: "Choose what happens when \"" + (dialog.agent.name || "") + "\" finishes."; wrapMode: Text.Wrap; Layout.fillWidth: true }
        Tick { id: pr; Layout.fillWidth: true; objectName: "draftPrBox"; text: "Open a draft pull request linked to the source"; enabled: dialog.agent.workspaceKind === "worktree" }
        Tick { id: comment; objectName: "finishCommentBox"; Layout.fillWidth: true; text: "Comment on the ticket or thread with a summary and PR link"; enabled: dialog.commentable }
        Tick { id: worktree; Layout.fillWidth: true; text: "Remove the worktree"; enabled: dialog.agent.workspaceKind === "worktree" }
        Tick { id: obsidian; Layout.fillWidth: true; text: "Export plan, decisions and summary to Obsidian" }
        QQC2.Label { objectName: "finishNoComment"; visible: !dialog.commentable; text: dialog.agent.sourceItemId ? (dialog.agent.sourceKind === "aws" ? "AWS items take no comments." : "Yumdrake runs take no comments.") : "Comment-back needs a source. Use Link to ticket... first."; opacity: 0.7; Layout.fillWidth: true; wrapMode: Text.Wrap }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: dialog.warnings.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText(dialog.warnings.join("\n"))
        }
    }
    footer: DialogButtons {
        id: buttons
        objectName: "finishButtons"
        acceptText: dialog.warnings.length > 0 ? "Close" : "Finish"
        cancelText: dialog.warnings.length > 0 ? "" : "Cancel"
        busy: dialog.busy
        enterSubmits: false // a pull request, a comment and the worktree: too much for a stray Return
        onRejected: dialog.close()
        onAccepted: {
            if (dialog.warnings.length > 0) { dialog.close(); return }
            dialog.busy = true
            // A box that is off for this agent may still hold the default of the settings: it is not asked for.
            app.call("sessions.finish", { id: dialog.agent.id, steps: {
                open_draft_pr: pr.enabled && pr.checked, comment_back: comment.enabled && comment.checked,
                remove_worktree: worktree.enabled && worktree.checked, export_to_obsidian: obsidian.checked } },
                function(ok, r, m) {
                    dialog.busy = false
                    if (!ok) { buttons.error = app.plainText(m); return }
                    if (r.warnings && r.warnings.length > 0) dialog.warnings = r.warnings; else dialog.close()
                })
        }
    }
}
