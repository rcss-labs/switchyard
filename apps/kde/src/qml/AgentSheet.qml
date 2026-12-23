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
    /// Whether a new agent is followed and steered from claude.ai and the Claude app; starts as Core's setting says.
    property bool remoteOn: true
    /// An older Core has no such setting, and then there is no switch.
    readonly property bool remoteAvailable: app.settings.remote_control !== undefined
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
    readonly property string agentName: agentBox.currentIndex === 1 ? "codex" : "claude"
    /// What the owner has on screen as the main folder; extra folders never repeat it.
    readonly property string mainPath: workspace.current === "worktree" ? repo.editText.trim() : workspace.current === "folder" ? folder.text.trim() : ""
    /// A remote host runs on another computer: its folders are typed as paths there, nothing of this computer is offered.
    readonly property bool remoteHost: hostBox.currentText !== "" && hostBox.currentText !== "local"
    function localPath(url) { return decodeURIComponent(url.toString().replace(/^file:\/\//, "")) }
    /// The suggestion for the repository arrived and the owner has chosen nothing since: put it in the field.
    function fillRepository(path) {
        if (!sheet.opened || sheet.busy || workspace.current !== "worktree") return
        const index = repo.find(path)
        if (index >= 0) repo.currentIndex = index
        else repo.editText = path
        base.text = ""
        applyRepoDefaults()
    }
    Connections { target: app.suggest; function onRepositorySuggested(path) { sheet.fillRepository(path) } }
    Connections { target: prompt.area; function onTextChanged() { if (sheet.opened && !sheet.sourced) app.suggest.textEdited(prompt.text, sheet.agentName) } }
    Connections { target: repo.contentItem; function onTextEdited() { app.suggest.ownerChose() } }
    onClosed: app.suggest.reset()
    onOpened: {
        app.suggest.reset()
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
        app.suggest.setHost("local")
        planFirst.checked = sourced ? app.settings.plan_first_sourced !== false : app.settings.plan_first_blank === true
        remoteOn = app.settings.remote_control !== false
        allFolders.checked = false
        applyRepoDefaults()
        refreshGaps()
        if (sourced) app.suggest.startForItem(String(sourceItem.id), sheet.agentName)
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
                objectName: "promptField"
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
                QQC2.RadioButton { id: wsRepo; text: "Repo + new worktree"; checked: workspace.current === "worktree"; onToggled: { workspace.current = "worktree"; app.suggest.ownerChose() } }
                QQC2.RadioButton { text: "Existing folder (no worktree)"; checked: workspace.current === "folder"; onToggled: { workspace.current = "folder"; app.suggest.ownerChose() } }
                QQC2.RadioButton { text: "Empty scratch folder"; checked: workspace.current === "scratch"; onToggled: { workspace.current = "scratch"; app.suggest.ownerChose() } }
            }

            QQC2.ComboBox {
                id: repo
                objectName: "repoBox"
                visible: workspace.current === "worktree"
                Kirigami.FormData.label: "Repo:"
                Layout.fillWidth: true
                editable: true
                implicitWidth: Kirigami.Units.gridUnit * 20 // a long path fills the field, it does not widen the sheet
                model: app.repos.map(r => r.path)
                onActivated: { app.suggest.ownerChose(); base.text = ""; sheet.applyRepoDefaults() }
                onAccepted: sheet.applyRepoDefaults()
            }
            // What the suggestion says about the field above: quiet lines, never an error.
            ColumnLayout {
                objectName: "suggestStatus"
                visible: workspace.current === "worktree" && (app.suggest.looking || app.suggest.reason !== "" || app.suggest.hint !== "" || app.suggest.problem !== "")
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                RowLayout {
                    visible: app.suggest.looking
                    spacing: Kirigami.Units.smallSpacing
                    QQC2.BusyIndicator { running: parent.visible; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
                    QQC2.Label { objectName: "suggestLooking"; text: "Finding the right repository\u2026"; opacity: 0.8 }
                }
                QQC2.Label { objectName: "suggestReason"; visible: text !== ""; Layout.fillWidth: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 20; wrapMode: Text.Wrap; opacity: 0.8; textFormat: Text.PlainText; text: app.suggest.reason }
                QQC2.Label { objectName: "suggestHint"; visible: text !== ""; Layout.fillWidth: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 20; wrapMode: Text.Wrap; opacity: 0.8; textFormat: Text.PlainText; text: app.suggest.hint }
                QQC2.Label { objectName: "suggestProblem"; visible: text !== ""; Layout.fillWidth: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 20; wrapMode: Text.Wrap; opacity: 0.8; textFormat: Text.PlainText; text: app.suggest.problem }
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

            // Other repositories and folders this agent may change. They are offered, never ticked for the owner.
            ColumnLayout {
                objectName: "alsoAllow"
                visible: !allFolders.checked
                Kirigami.FormData.label: "Also allow changes in:"
                Kirigami.FormData.labelAlignment: Qt.AlignTop
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                Repeater {
                    model: app.suggest.also
                    QQC2.CheckBox {
                        required property int index
                        required property var modelData
                        objectName: "alsoRepo" + index
                        visible: modelData.path !== sheet.mainPath
                        Layout.fillWidth: true
                        Layout.maximumWidth: Kirigami.Units.gridUnit * 26
                        text: app.plainText(modelData.name)
                        checked: modelData.checked
                        onToggled: app.suggest.setAlsoChecked(index, checked)
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.text: app.plainText(modelData.path)
                        Accessible.description: modelData.path
                    }
                }
                Repeater {
                    model: app.suggest.added
                    RowLayout {
                        required property int index
                        required property var modelData
                        objectName: "addedFolder" + index
                        Layout.fillWidth: true
                        QQC2.Label { textFormat: Text.PlainText; text: modelData.path; font.family: "monospace"; elide: Text.ElideMiddle; Layout.fillWidth: true; Layout.maximumWidth: Kirigami.Units.gridUnit * 24 }
                        QQC2.ToolButton { icon.name: "edit-delete"; text: "Remove"; display: QQC2.AbstractButton.IconOnly; onClicked: app.suggest.removeAdded(index)
                            QQC2.ToolTip.visible: hovered; QQC2.ToolTip.text: "Remove " + app.plainText(modelData.path) }
                    }
                }
                QQC2.Button { objectName: "addFolderButton"; visible: !sheet.remoteHost; text: "Add folder\u2026"; icon.name: "folder-new"; onClicked: addFolderDialog.open() }
                RowLayout {
                    visible: sheet.remoteHost
                    Layout.fillWidth: true
                    QQC2.TextField {
                        id: typedFolder
                        objectName: "typedFolder"
                        Layout.fillWidth: true
                        Layout.maximumWidth: Kirigami.Units.gridUnit * 24
                        font.family: "monospace"
                        placeholderText: "Folder on " + app.plainText(hostBox.currentText) + ", for example ~/shared"
                        text: app.suggest.typed
                        onTextEdited: app.suggest.setTyped(text)
                        onAccepted: app.suggest.addTyped()
                    }
                    QQC2.Button { objectName: "addTypedButton"; text: "Add"; enabled: typedFolder.text.trim() !== ""; onClicked: app.suggest.addTyped() }
                }
            }

            ColumnLayout {
                Kirigami.FormData.label: "Allow all folders:"
                Kirigami.FormData.buddyFor: allFolders
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Switch {
                    id: allFolders
                    objectName: "allFoldersSwitch"
                    Accessible.name: "Allow all folders"
                    Accessible.description: allFoldersHelp.text
                }
                QQC2.Label {
                    id: allFoldersHelp
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 20
                    wrapMode: Text.Wrap
                    opacity: 0.8
                    font: Kirigami.Theme.smallFont
                    text: "No questions about folders: the agent reads and changes everything on that computer, your logins and keys and Switchyard's own data included. It could approve its own requests."
                }
            }

            QQC2.ComboBox { id: agentBox; objectName: "agentBox"; Kirigami.FormData.label: "Agent:"; model: ["claude", "codex"]; displayText: currentIndex === 1 ? "Codex" : "Claude Code"; onCurrentIndexChanged: if (sheet.opened) sheet.refreshGaps() }
            QQC2.ComboBox { id: policyBox; Kirigami.FormData.label: "Policy:"; model: app.policyNames }
            QQC2.ComboBox { id: hostBox; objectName: "hostBox"; Kirigami.FormData.label: "Host:"; model: app.hostNames; onCurrentTextChanged: if (sheet.opened) { app.suggest.setHost(currentText); sheet.refreshGaps() } }

            QQC2.CheckBox {
                id: planFirst
                Kirigami.FormData.label: "Plan first:"
                text: "Agent proposes a plan before it works"
                enabled: sheet.sourced || prompt.text.trim() !== ""
            }

            ColumnLayout {
                objectName: "remoteControl"
                visible: sheet.remoteAvailable
                Kirigami.FormData.label: "Remote control:"
                Kirigami.FormData.buddyFor: remoteSwitch
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Switch {
                    id: remoteSwitch
                    objectName: "remoteControlSwitch"
                    enabled: sheet.agentName === "claude"
                    checked: sheet.agentName === "claude" && sheet.remoteOn // Codex cannot do it for one agent: off, and not asked
                    onToggled: sheet.remoteOn = checked
                    Accessible.name: "Remote control"
                    Accessible.description: remoteHelp.text
                }
                QQC2.Label {
                    id: remoteHelp
                    objectName: "remoteControlHelp"
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 20
                    wrapMode: Text.Wrap
                    opacity: 0.8
                    font: Kirigami.Theme.smallFont
                    text: sheet.agentName === "claude" ? "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
                                                       : "Codex cannot do this for a single agent yet."
                }
            }
        }

        KnownGaps { objectName: "sheetKnownGaps"; Layout.fillWidth: true; gaps: sheet.knownGaps }

        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
    }

    // Always in view: the form scrolls, the buttons do not.
    footer: DialogButtons {
        objectName: "sheetButtons"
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
            if (sheet.remoteAvailable && sheet.agentName === "claude") request.remoteControl = remoteSwitch.checked
            // The root folder holds every other one, so nothing else is sent with it.
            const extra = allFolders.checked ? ["/"] : app.suggest.extraFolders(sheet.mainPath)
            if (extra.length > 0) request.extraFolders = extra
            app.suggest.ownerChose() // the request is what is on screen; a late answer must not change it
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

    FolderDialog { id: addFolderDialog; onAccepted: app.suggest.addFolder(sheet.localPath(selectedFolder)) }
    FolderDialog { id: folderDialog; onAccepted: folder.text = selectedFolder.toString().replace("file://", "") }
}
