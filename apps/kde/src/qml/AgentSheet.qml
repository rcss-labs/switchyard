import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "New agent" (blank, design 12.4 screen 2a) and, when `sourceItem` is set, "Send to agent" (screen 2).
SyDialog {
    id: sheet
    /// The task, as the jump field fills it in.
    property alias task: prompt.text
    property var sourceItem: null
    readonly property bool sourced: sourceItem !== null && sourceItem !== undefined
    property bool busy: false
    /// Whether a new agent is followed and steered from claude.ai and the Claude app; starts as Core's setting says.
    property bool remoteOn: true
    /// An older Core has no such setting, and then there is no switch.
    readonly property bool remoteAvailable: app.settings.remote_control !== undefined
    signal created(string id)
    /// "Save as template" of what the form says.
    signal saveAsTemplate(var values)
    objectName: "agentSheet"
    /// The chosen template, empty for none; what the owner typed into its blanks.
    property string templateKey: ""
    property var blankValues: ({})
    readonly property var template: templateKey === "" || app.templates.revision < 0 ? ({}) : app.templates.stored(templateKey)
    readonly property var use: templateKey === "" ? ({}) : app.templates.use(template, sourced ? sourceItem : {}, blankValues)

    /// A template's computer stays a choice when it is gone: the start then fails, and never runs here instead.
    readonly property var hostChoices: app.hostNames.concat(template.host && app.hostNames.indexOf(template.host) < 0 ? [template.host] : [])
    /// Fills the form from a template; "" empties it again.
    function useTemplate(key) {
        templateKey = key // what was typed into blanks stays: a field of the same name keeps showing it
        app.suggest.ownerChose()
        const t = key === "" ? {} : app.templates.stored(key)
        name.text = sourced ? sourceItem.title : (t.name || "")
        workspace.current = sourced ? "worktree" : (t.workspace || "worktree")
        branch.text = ""
        base.text = ""
        folder.text = t.workspace === "folder" ? (t.repo_path || "") : ""
        if (t.repo_path && t.workspace !== "folder") {
            const index = repo.find(t.repo_path)
            if (index >= 0) repo.currentIndex = index
            else repo.editText = t.repo_path
            repo.kept = repo.editText
        }
        applyRepoDefaults()
        if (t.base_branch) base.text = t.base_branch
        agentBox.currentIndex = Math.max(0, ["claude", "codex"].indexOf(t.agent || app.settings.default_agent || "claude"))
        hostBox.currentIndex = Math.max(0, hostChoices.indexOf(t.host || "local"))
        remoteOn = t.remote_control !== undefined ? t.remote_control : app.settings.remote_control !== false
    }
    /// What the form says, as app.createAgent takes it.
    function request() {
        const kind = sheet.sourced ? "worktree" : workspace.current
        const request = {
            name: name.text.trim() !== "" ? name.text.trim() : (sheet.sourced ? sheet.sourceItem.title : "Untitled agent"),
            workspace: kind,
            agent: agentBox.currentIndex === 1 ? "codex" : "claude",
            host: chosenHost
        }
        if (kind === "worktree") {
            request.repoPath = repo.editText.trim()
            request.branch = branch.text.trim() !== "" ? branch.text.trim() : branch.placeholderText
            request.baseBranch = base.text.trim()
        }
        if (kind === "folder") request.folderPath = folder.text.trim()
        if (sheet.remoteAvailable && sheet.agentName === "claude") request.remoteControl = remoteSwitch.checked
        if (sheet.sourced) request.sourceItemId = sheet.sourceItem.id
        if (sheet.templateKey !== "") request.firstPrompt = sheet.use.message
        else if (!sheet.sourced) request.firstPrompt = prompt.text
        if (app.attachments.supported && chips.files && chips.files.paths.length > 0) request.attachments = chips.files.paths
        if (app.bundles.supported && chips.files && chips.files.bundlePaths.length > 0) request.bundles = chips.files.bundlePaths
        return request
    }
    /// The computer of the agent cannot take files yet: the owner is asked whether to start without them.
    property bool offerWithout: false
    function send(withFiles) {
        const request = sheet.request()
        if (!withFiles) delete request.attachments
        app.suggest.ownerChose() // the request is what is on screen; a late answer must not change it
        sheet.busy = true
        sheet.offerWithout = false
        app.createAgent(request, function(ok, r, m) {
            sheet.busy = false
            if (!ok) {
                error.text = app.plainText(m)
                sheet.offerWithout = !!request.attachments && m.indexOf("Update Switchyard on") >= 0
                return
            }
            chips.files.clear()
            sheet.close()
            sheet.created(r.id)
        })
    }
    /// The form as a template to look at and save.
    function asTemplate() {
        const t = Object.assign({}, template, {
            name: name.text.trim() || template.name || "",
            workspace: workspace.current,
            agent: agentName,
            host: chosenHost === "local" ? "" : chosenHost,
            repo_path: workspace.current === "folder" ? folder.text.trim() : workspace.current === "worktree" ? repo.editText.trim() : "",
            base_branch: workspace.current === "worktree" ? base.text.trim() : "",
            first_prompt: templateKey !== "" ? template.first_prompt : prompt.text
        })
        for (const field of ["host", "repo_path", "base_branch"]) if (t[field] === "") delete t[field]
        return t
    }
    title: sourced ? "Send to agent" : "New agent"
    preferredWidth: Kirigami.Units.gridUnit * 40

    readonly property string chosenHost: hostChoices[hostBox.currentIndex] || "local"
    onChosenHostChanged: if (visible) app.suggest.setHost(chosenHost)
    function slug(text) { return (text || "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) }
    function suggestedBranch() {
        // A Slack item's number is an internal id: its title alone names the branch.
        if (sourced && sheet.sourceItem.source === "slack") return slug(sheet.sourceItem.title) || "slack"
        if (sourced) return sheet.sourceItem.externalId.replace(/[^A-Za-z0-9._-]+/g, "-") + "-" + slug(sheet.sourceItem.title)
        const d = new Date()
        return "scratch/" + d.getFullYear() + "-" + ("0" + (d.getMonth() + 1)).slice(-2) + "-" + ("0" + d.getDate()).slice(-2) + "-1"
    }
    function repoByPath(path) { for (const r of app.repos) if (r.path === path) return r; return null }
    /// The tool with more left when the form opened; empty when the owner asked for no suggestion.
    property string limitSuggestion: ""
    function applyRepoDefaults() {
        const r = repoByPath(repo.editText)
        if (!r) return
        if (base.text === "") base.text = r.default_base_branch
        agentBox.currentIndex = Math.max(0, ["claude", "codex"].indexOf(r.default_agent))
    }
    readonly property string agentName: agentBox.currentIndex === 1 ? "codex" : "claude"
    /// The suggestion for the repository arrived and the owner has chosen nothing since: put it in the field.
    function fillRepository(path) {
        if (!sheet.visible || sheet.busy || workspace.current !== "worktree") return
        const index = repo.find(path)
        if (index >= 0) repo.currentIndex = index
        else repo.editText = path
        repo.kept = repo.editText
        base.text = ""
        applyRepoDefaults()
    }
    Connections { target: app.suggest; function onRepositorySuggested(path) { sheet.fillRepository(path) } }
    Connections { target: prompt.area; function onTextChanged() { if (sheet.visible && !sheet.sourced && sheet.templateKey === "") app.suggest.textEdited(prompt.text, sheet.agentName) } }
    Connections { target: repo.contentItem; function onTextEdited() { repo.kept = repo.editText; app.suggest.ownerChose() } }
    onClosed: app.suggest.reset()
    onOpened: if (!sourced && templateKey === "" && prompt.text !== "") app.suggest.textEdited(prompt.text, sheet.agentName)
    // Before the sheet slides in: what is put into it from then on (the task of the jump field, typing) stays.
    onAboutToShow: {
        app.suggest.reset()
        templateKey = ""; blankValues = ({})
        busy = false; error.text = ""; offerWithout = false
        if (chips.files) chips.files.clear()
        name.text = sourced ? sourceItem.title : ""
        branch.text = ""
        base.text = ""
        prompt.text = ""
        folder.text = ""
        workspace.current = "worktree"
        repo.currentIndex = app.repos.length > 0 ? 0 : -1
        if (app.repos.length === 0) repo.editText = ""
        repo.kept = repo.editText
        // Decided when the form opens: a figure that arrives later does not change the choice.
        limitSuggestion = app.limits.suggested()
        agentBox.currentIndex = Math.max(0, ["claude", "codex"].indexOf(limitSuggestion || app.settings.default_agent || "claude"))
        hostBox.currentIndex = 0
        app.suggest.setHost("local")
        remoteOn = app.settings.remote_control !== false
        applyRepoDefaults()
        if (sourced) app.suggest.startForItem(String(sourceItem.id), sheet.agentName)
    }

    QtObject { id: workspace; property string current: "worktree" }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        TemplateCards {
            Layout.fillWidth: true
            visible: app.templates.supported && app.templates.list.length > 0
            chosen: sheet.templateKey
            onPicked: (key) => sheet.useTemplate(key)
        }
        // One field for every blank that the ticket did not fill, then the message as it will be sent.
        ColumnLayout {
            visible: sheet.templateKey !== ""
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                // By name only, so that typing does not rebuild the fields.
                model: (sheet.use.blanks || []).join("\n").split("\n").filter(b => b !== "")
                ColumnLayout {
                    id: blank
                    required property string modelData
                    Layout.fillWidth: true
                    spacing: 2
                    QQC2.Label { textFormat: Text.PlainText; text: blank.modelData; font.bold: true }
                    QQC2.TextField {
                        objectName: "blank_" + blank.modelData
                        Layout.fillWidth: true
                        placeholderText: app.plainText("{" + blank.modelData + "}")
                        Accessible.name: blank.modelData
                        Keys.onPressed: (event) => chips.paste(event)
                        Component.onCompleted: text = sheet.blankValues[blank.modelData] || ""
                        onTextChanged: {
                            const next = Object.assign({}, sheet.blankValues)
                            next[blank.modelData] = text
                            sheet.blankValues = next
                        }
                    }
                }
            }
            QQC2.Label { visible: preview.visible; text: "First message"; font.bold: true }
            Rectangle {
                id: preview
                visible: (sheet.template.first_prompt || "") !== ""
                Layout.fillWidth: true
                implicitHeight: Math.min(message.implicitHeight + Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 10)
                radius: Kirigami.Units.cornerRadius
                color: Qt.alpha(Kirigami.Theme.textColor, 0.045)
                Flickable {
                    anchors.fill: parent
                    anchors.margins: Kirigami.Units.largeSpacing
                    contentHeight: message.implicitHeight
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    Text {
                        id: message
                        objectName: "templateMessagePreview"
                        width: parent.width
                        textFormat: Text.RichText // made of escaped text by app.templates
                        wrapMode: Text.Wrap
                        color: Kirigami.Theme.textColor
                        text: sheet.use.html || ""
                    }
                }
            }
        }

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
                visible: !sheet.sourced && sheet.templateKey === ""
                Kirigami.FormData.label: "What should it do?"
                Layout.fillWidth: true
                rows: 5
                placeholderText: "Leave it empty to start at a blank terminal."
            }
            AttachmentChips {
                id: chips
                Kirigami.FormData.label: "Files:"
                Layout.fillWidth: true
                DropArea { // over the whole sheet: inside the form, the layout would size it
                    parent: sheet.contentItem
                    anchors.fill: parent
                    enabled: chips.visible
                    keys: ["text/uri-list"]
                    onDropped: (drop) => { if (chips.files.addUrls(drop.urls)) drop.accept() }
                }
            }
            Connections { target: prompt.area.Keys; function onPressed(event) { chips.paste(event) } }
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
                /// The repository meant; a change of the list must not put another one in its place.
                property string kept: ""
                onModelChanged: {
                    if (kept === "") { kept = editText; sheet.applyRepoDefaults() }
                    else if (editText !== kept) editText = kept
                }
                onActivated: { kept = currentText; app.suggest.ownerChose(); base.text = ""; sheet.applyRepoDefaults() }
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
                placeholderText: sheet.use.branch || sheet.suggestedBranch()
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

            QQC2.ComboBox { id: agentBox; objectName: "agentBox"; Kirigami.FormData.label: "Agent:"; model: ["claude", "codex"]; displayText: currentIndex === 1 ? "Codex" : "Claude Code" }
            QQC2.Label {
                objectName: "agentLimitHint"
                visible: sheet.limitSuggestion !== "" && sheet.agentName === sheet.limitSuggestion
                textFormat: Text.PlainText
                opacity: 0.8
                text: app.limits.toolName(sheet.limitSuggestion) + " has more left"
            }
            QQC2.ComboBox { id: hostBox; objectName: "hostBox"; Kirigami.FormData.label: "Host:"; model: sheet.hostChoices.map(h => app.hostNames.indexOf(h) < 0 ? h + " (not found)" : h) }

            Flow {
                id: worksAs
                objectName: "worksAs"
                visible: app.account.supported
                Kirigami.FormData.label: "Works as:"
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 20
                spacing: Kirigami.Units.smallSpacing
                readonly property var preview: app.account.revision >= 0 ? app.account.preview : ({})
                readonly property string repoPath: workspace.current === "worktree" ? repo.editText.trim() : workspace.current === "folder" ? folder.text.trim() : ""
                readonly property string asked: sheet.visible && app.account.supported ? repoPath + "\n" + sheet.chosenHost : ""
                onAskedChanged: if (asked !== "") previewWait.restart()
                Timer { id: previewWait; interval: 300; onTriggered: app.account.previewFor(worksAs.repoPath, sheet.chosenHost) }
                PlainLine { visible: !worksAs.preview.loaded; opacity: 0.7; text: "Not known yet" }
                AccountMarks { width: parent.width; account: worksAs.preview.account || ({}); prefix: "sheetMark_" }
                QQC2.Button { objectName: "sheetAskAws"; visible: worksAs.preview.askable === true; text: "Ask AWS"; flat: true; onClicked: app.account.previewFor(worksAs.repoPath, sheet.chosenHost, true) }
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


        QQC2.Button {
            objectName: "saveAsTemplate"
            visible: app.templates.supported
            text: "Save as template\u2026"
            icon.name: "document-save-as"
            flat: true
            onClicked: sheet.saveAsTemplate(sheet.asTemplate())
        }
        Kirigami.InlineMessage { id: error; objectName: "sheetError"; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        QQC2.Button { objectName: "startWithoutFiles"; visible: sheet.offerWithout && error.text !== ""; enabled: !sheet.busy; text: "Start without the files"; onClicked: sheet.send(false) }
    }

    // Always in view: the form scrolls, the buttons do not.
    footer: DialogButtons {
        objectName: "sheetButtons"
        acceptText: sheet.sourced ? "Send to agent" : "Start agent"
        busy: sheet.busy
        acceptEnabled: (workspace.current !== "worktree" || repo.editText.trim() !== "")
                       && (workspace.current !== "folder" || folder.text.trim() !== "")
                       && (sheet.templateKey === "" || sheet.use.complete === true)
        onRejected: sheet.close()
        onAccepted: sheet.send(true)
    }

    FolderDialog { id: folderDialog; onAccepted: folder.text = selectedFolder.toString().replace("file://", "") }
}
