import QtQuick

SettingsPane {
    id: pane
    title: "Finishing work"
    saveName: "finishSave"
    draftFrom: (settings) => {
        const d = settings.finish_defaults || {}
        return { finish_defaults: { open_draft_pr: d.open_draft_pr !== false, comment_back: d.comment_back !== false,
                                    remove_worktree: d.remove_worktree !== false, export_to_obsidian: d.export_to_obsidian === true } }
    }
    fill: (draft) => {
        const d = draft.finish_defaults
        pr.checked = d.open_draft_pr
        comment.checked = d.comment_back
        worktree.checked = d.remove_worktree
        obsidian.checked = d.export_to_obsidian
    }
    collect: () => ({ finish_defaults: { open_draft_pr: pr.checked, comment_back: comment.checked, remove_worktree: worktree.checked, export_to_obsidian: obsidian.checked } })
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }

    Card {
        title: "When an agent finishes"
        note: "What happens when an agent finishes. Each step can be changed per agent in the Finish dialog."
        SwitchRow { id: pr; switchName: "finishPr"; label: "Open a draft pull request linked to the source" }
        SwitchRow { id: comment; label: "Comment on the ticket or thread with a summary and PR link (tagged via Switchyard)" }
        SwitchRow { id: worktree; label: "Remove the worktree" }
        SwitchRow { id: obsidian; label: "Export plan, decisions and summary to Obsidian" }
    }
}
