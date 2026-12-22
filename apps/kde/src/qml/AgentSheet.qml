import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "New agent" (blank, design 12.4 screen 2a) and, when `sourceItem` is set, "Send to agent" (screen 2).
SyDialog {
    id: sheet
    property var sourceItem: null
    readonly property bool sourced: sourceItem !== null && sourceItem !== undefined
    property bool busy: false
    /// What the sandbox cannot cover for the chosen agent and host (policies.known_gaps). Empty when Core cannot say.
    property var knownGaps: []
    property int gapsRequest: 0
    function refreshGaps() {
        const request = ++gapsRequest
        const params = { agent: agentBox.currentIndex === 1 ? "codex" : "claude" }
        if (hostBox.currentText !== "") params.host = hostBox.currentText
        app.call("policies.known_gaps", params, function(ok, result) {
            if (request === sheet.gapsRequest) sheet.knownGaps = ok && result && result.length !== undefined ? result : []
        })
    }
    signal created(string id)
    title: sourced ? "Send to agent" : "New agent"
    preferredWidth: Kirigami.Units.gridUnit * 40

    function slug(text) { return (text || "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) }
    function suggestedBranch() {
        if (sourced) return sheet.sourceItem.externalId.replace(/[^A-Za-z0-9._-]+/g, "-") + "-" + slug(sheet.sourceItem.title)
        const d = new Date()
        return "scratch/" + d.getFullYear() + "-" + ("0" + (d.getMonth() + 1)).slice(-2) + "-" + ("0" + d.getDate()).slice(-2) + "-1"
    }
    function repoByPath(path) { for (const r of app.repos) if (r.path === path) return r; return null }
    function applyRepoDefaults() {
        const r = repoByPath(repo.editText)
        if (!r) return
        if (base.text === "") base.text = r.default_base_branch
        agentBox.currentIndex = Math.max(0, ["claude", "codex"].indexOf(r.default_agent))
        const p = policyBox.find(r.default_policy)
        if (p >= 0) policyBox.currentIndex = p
    }
    onOpened: {
        busy = false; error.text = ""; knownGaps = []
        name.text = sourced ? sourceItem.title : ""
        branch.text = ""
        base.text = ""
        prompt.text = ""
        folder.text = ""
        workspace.current = "worktree"
        repo.currentIndex = app.repos.length > 0 ? 0 : -1
        if (app.repos.length === 0) repo.editText = ""
        agentBox.currentIndex = Math.max(0, ["claude", "codex"].indexOf(app.settings.default_agent || "claude"))
        const p = policyBox.find(app.settings.default_policy || "balanced")
        policyBox.currentIndex = p >= 0 ? p : 0
        hostBox.currentIndex = 0
        planFirst.checked = sourced ? app.settings.plan_first_sourced !== false : app.settings.plan_first_blank === true
        applyRepoDefaults()
        refreshGaps()
    }

    QtObject { id: workspace; property string current: "worktree" }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        Kirigami.FormLayout {
            Layout.fillWidth: true

            TextBlock {
                visible: sheet.sourced
                Kirigami.FormData.label: "What it is about:"
                Layout.fillWidth: true
                rows: 7
                readOnly: true
                text: sheet.sourced ? sheet.sourceItem.title + "\n" + sheet.sourceItem.url + "\n\n(source text, treated as untrusted)\n" + sheet.sourceItem.body : ""
            }
            TextBlock {
                id: prompt
                visible: !sheet.sourced
                Kirigami.FormData.label: "What should it do?"
                Layout.fillWidth: true
                rows: 5
                placeholderText: "Leave it empty to start at a blank terminal."
            }
            QQC2.TextField {
                id: name
                Kirigami.FormData.label: "Name:"
                Layout.fillWidth: true
                placeholderText: "Untitled agent"
            }

            ColumnLayout {
                visible: !sheet.sourced
                Kirigami.FormData.label: "Workspace:"
                Kirigami.FormData.buddyFor: wsRepo
                QQC2.RadioButton { id: wsRepo; text: "Repo + new worktree"; checked: workspace.current === "worktree"; onToggled: workspace.current = "worktree" }
                QQC2.RadioButton { text: "Existing folder (no worktree)"; checked: workspace.current === "folder"; onToggled: workspace.current = "folder" }
                QQC2.RadioButton { text: "Empty scratch folder"; checked: workspace.current === "scratch"; onToggled: workspace.current = "scratch" }
            }

            QQC2.ComboBox {
                id: repo
                visible: workspace.current === "worktree"
                Kirigami.FormData.label: "Repo:"
                Layout.fillWidth: true
                editable: true
                model: app.repos.map(r => r.path)
                onActivated: { base.text = ""; sheet.applyRepoDefaults() }
                onAccepted: sheet.applyRepoDefaults()
            }
            QQC2.TextField {
                id: branch
                visible: workspace.current === "worktree"
                Kirigami.FormData.label: "Branch:"
                Layout.fillWidth: true
                font.family: "monospace"
                placeholderText: sheet.suggestedBranch()
            }
            QQC2.TextField {
                id: base
                visible: workspace.current === "worktree"
                Kirigami.FormData.label: "Base branch:"
                Layout.fillWidth: true
                font.family: "monospace"
                placeholderText: "main"
            }

            RowLayout {
                visible: workspace.current === "folder"
                Kirigami.FormData.label: "Folder:"
                Layout.fillWidth: true
                QQC2.TextField { id: folder; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "/path/to/folder" }
                QQC2.Button { text: "Browse..."; icon.name: "document-open-folder"; onClicked: folderDialog.open() }
            }
            Kirigami.InlineMessage {
                visible: workspace.current === "folder"
                Layout.fillWidth: true
                type: Kirigami.MessageType.Warning
                text: "The agent runs in this folder as it is. Edits land directly in it, with no worktree to throw away."
            }
            QQC2.Label {
                textFormat: Text.PlainText
                visible: workspace.current === "scratch"
                Kirigami.FormData.label: "Folder:"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: (app.settings.scratch_root || "~/switchyard/scratch") + "/<id>, created with git init so the Diff tab works"
            }

            QQC2.ComboBox { id: agentBox; objectName: "agentBox"; Kirigami.FormData.label: "Agent:"; model: ["claude", "codex"]; displayText: currentIndex === 1 ? "Codex" : "Claude Code"; onCurrentIndexChanged: if (sheet.opened) sheet.refreshGaps() }
            QQC2.ComboBox { id: policyBox; Kirigami.FormData.label: "Policy:"; model: app.policyNames }
            QQC2.ComboBox { id: hostBox; objectName: "hostBox"; Kirigami.FormData.label: "Host:"; model: app.hostNames; onCurrentTextChanged: if (sheet.opened) sheet.refreshGaps() }

            QQC2.CheckBox {
                id: planFirst
                Kirigami.FormData.label: "Plan first:"
                text: "Agent proposes a plan before it works"
                enabled: sheet.sourced || prompt.text.trim() !== ""
            }
        }

        KnownGaps { objectName: "sheetKnownGaps"; Layout.fillWidth: true; gaps: sheet.knownGaps }

        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }

        DialogButtons {
            acceptText: sheet.sourced ? "Send to agent" : "Start agent"
            busy: sheet.busy
            acceptEnabled: (workspace.current !== "worktree" || repo.editText.trim() !== "")
                           && (workspace.current !== "folder" || folder.text.trim() !== "")
            onRejected: sheet.close()
            onAccepted: {
                const kind = sheet.sourced ? "worktree" : workspace.current
                const request = {
                    name: name.text.trim() !== "" ? name.text.trim() : (sheet.sourced ? sheet.sourceItem.title : "Untitled agent"),
                    workspace: kind,
                    agent: agentBox.currentIndex === 1 ? "codex" : "claude",
                    policy: policyBox.currentText,
                    host: hostBox.currentText,
                    planFirst: planFirst.enabled && planFirst.checked
                }
                if (kind === "worktree") {
                    request.repoPath = repo.editText.trim()
                    request.branch = branch.text.trim() !== "" ? branch.text.trim() : branch.placeholderText
                    request.baseBranch = base.text.trim()
                }
                if (kind === "folder") request.folderPath = folder.text.trim()
                if (sheet.sourced) request.sourceItemId = sheet.sourceItem.id
                else request.firstPrompt = prompt.text
                sheet.busy = true
                app.createAgent(request, function(ok, r, m) {
                    sheet.busy = false
                    if (!ok) { error.text = m; return }
                    sheet.close()
                    sheet.created(r.id)
                })
            }
        }
    }

    FolderDialog { id: folderDialog; onAccepted: folder.text = selectedFolder.toString().replace("file://", "") }
}
