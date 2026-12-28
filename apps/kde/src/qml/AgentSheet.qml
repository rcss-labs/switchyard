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
    /// Words that came with a place from the desktop's search, as the field holds them; empty once the owner changed
    /// them. Until then they reach no program and no AI: no repository is suggested for them.
    property string given: ""
    property bool giving: false
    function give(text) {
        giving = true
        task = text
        given = prompt.text // as the field has it: it turns a no-break space into a plain one
        giving = false
    }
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
    property bool folderFromTemplate: false
    /// The owner chose the agent (or a template did): another place does not change it.
    property bool agentPicked: false
    /// A suggestion that came while another place was chosen: put in once the repository is the place again.
    property string suggestedRepo: ""
    /// The owner or a template chose the repository: a suggestion that waited does not replace it.
    property bool repoChosen: false
    /// Fills the form from a template; "" empties it again.
    function useTemplate(key) {
        templateKey = key // what was typed into blanks stays: a field of the same name keeps showing it
        app.suggest.ownerChose()
        const t = key === "" ? {} : app.templates.stored(key)
        name.text = sourced ? sourceItem.title : (t.name || "")
        workspace.current = t.workspace || "worktree"
        branch.text = ""
        base.text = ""
        // A folder the owner typed stays; one that came from a template goes with it.
        if (t.workspace === "folder" && t.repo_path) { folder.text = t.repo_path; folderFromTemplate = true }
        else if (folderFromTemplate) { folder.text = ""; folderFromTemplate = false }
        agentPicked = !!t.agent
        if (t.repo_path && t.workspace !== "folder") {
            suggestedRepo = "" // the template names the repository: the suggestion is not put over it
            repoChosen = true
            const index = repo.find(t.repo_path)
            if (index >= 0) repo.currentIndex = index
            else repo.editText = t.repo_path
            repo.kept = repo.editText
        }
        applyRepoDefaults()
        if (t.base_branch) base.text = t.base_branch
        agentBox.select(t.agent || app.settings.default_agent || "claude")
        hostBox.currentIndex = Math.max(0, hostChoices.indexOf(t.host || "local"))
        remoteOn = t.remote_control !== undefined ? t.remote_control : app.settings.remote_control !== false
    }
    /// What the form says, as app.createAgent takes it.
    function request() {
        const kind = workspace.current
        const request = {
            name: name.text.trim() !== "" ? name.text.trim() : (sheet.sourced ? sheet.sourceItem.title : "Untitled agent"),
            workspace: kind,
            agent: sheet.agentName,
            host: chosenHost
        }
        if (kind === "worktree") {
            request.repoPath = repo.editText.trim()
            request.branch = branch.text.trim() !== "" ? branch.text.trim() : branch.placeholderText
            request.baseBranch = base.text.trim()
        }
        if (kind === "folder") request.folderPath = folder.text.trim()
        if (sheet.remoteAvailable && sheet.canRemote) request.remoteControl = remoteSwitch.checked
        if (sheet.sourced) request.sourceItemId = sheet.sourceItem.id
        if (sheet.templateKey !== "") request.firstPrompt = sheet.use.message
        else if (!sheet.sourced) request.firstPrompt = prompt.text
        if (app.attachments.supported && chips.files && chips.files.paths.length > 0) request.attachments = chips.files.paths
        if (app.bundles.supported && chips.files && chips.files.bundlePaths.length > 0) request.bundles = chips.files.bundlePaths
        return request
    }
    /// The computer of the agent cannot take files yet: the owner is asked whether to start without them.
    property bool offerWithout: false
    /// Why the last start was refused.
    property string error: ""
    function send(withFiles) {
        const request = sheet.request()
        if (!withFiles) delete request.attachments
        app.suggest.ownerChose() // the request is what is on screen; a late answer must not change it
        sheet.busy = true
        sheet.offerWithout = false
        app.createAgent(request, function(ok, r, m) {
            sheet.busy = false
            if (!ok) {
                sheet.error = app.plainText(m)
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
    preferredWidth: Look.size(640)

    readonly property string chosenHost: hostChoices[hostBox.currentIndex] || "local"
    onChosenHostChanged: if (visible) app.suggest.setHost(chosenHost)
    function slug(text) { return (text || "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) }
    function suggestedBranch() {
        // A Slack item's number is an internal id: its title alone names the branch.
        if (sourced && sheet.sourceItem.source === "slack") return slug(sheet.sourceItem.title) || "slack"
        if (sourced && sheet.sourceItem.source === "yumdrake")
            return "run-" + sheet.sourceItem.externalId.split("/").pop() + "-" + slug(sheet.sourceItem.title)
        // An alarm's id is an ARN and a cost's holds the account: neither is put into a branch.
        if (sourced && sheet.sourceItem.source === "aws") {
            const kind = sheet.sourceItem.externalId.startsWith("cost/") ? "cost" : "alarm"
            const name = slug(sheet.sourceItem.title).replace(/-+$/, "")
            return name ? kind + "-" + name : kind
        }
        if (sourced) return sheet.sourceItem.externalId.replace(/[^A-Za-z0-9._-]+/g, "-") + "-" + slug(sheet.sourceItem.title)
        const d = new Date()
        return "scratch/" + d.getFullYear() + "-" + ("0" + (d.getMonth() + 1)).slice(-2) + "-" + ("0" + d.getDate()).slice(-2) + "-1"
    }
    function repoByPath(path) { for (const r of app.repos) if (r.path === path) return r; return null }
    /// The tool with more left when the form opened; empty when the owner asked for no suggestion.
    property string limitSuggestion: ""
    function applyRepoDefaults() {
        if (workspace.current !== "worktree") return // the default of a repository that is not used does not count
        const r = repoByPath(repo.editText)
        if (!r) return
        if (base.text === "") base.text = r.default_base_branch
        if (!agentPicked) agentBox.select(r.default_agent) // an agent the owner chose stays
    }
    /// Another place: the agent follows the repository only while it is the place, unless the owner chose one.
    function placeChosen(id) {
        workspace.current = id
        if (id === "worktree") {
            if (suggestedRepo !== "") { const path = suggestedRepo; suggestedRepo = ""; if (!repoChosen) fillRepository(path) }
            if (!agentPicked) applyRepoDefaults()
        } else if (!agentPicked) agentBox.select(limitSuggestion || app.settings.default_agent || "claude")
    }
    readonly property string agentName: agentBox.wire
    readonly property var agentKind: app.kindByWire[agentName] || ({ name: agentName, abilities: {} })
    readonly property bool canRemote: agentKind.abilities.remote_control === true
    /// The suggestion for the repository arrived and the owner has chosen nothing since: put it in the field.
    function fillRepository(path) {
        if (!sheet.visible || sheet.busy) return
        if (workspace.current !== "worktree") { suggestedRepo = path; return }
        const index = repo.find(path)
        if (index >= 0) repo.currentIndex = index
        else repo.editText = path
        repo.kept = repo.editText
        base.text = ""
        applyRepoDefaults()
    }
    Connections { target: agentBox; function onActivated() { sheet.agentPicked = true } }
    Connections { target: app.suggest; function onRepositorySuggested(path) { sheet.fillRepository(path) } }
    Connections { target: prompt.area; function onTextChanged() {
        // White space alone is no edit: a stray Return must not send words the owner has not read.
        if (sheet.giving || (sheet.given !== "" && prompt.text.replace(/\s/g, "") === sheet.given.replace(/\s/g, ""))) return
        sheet.given = ""
        if (sheet.visible && !sheet.sourced && sheet.templateKey === "") app.suggest.textEdited(prompt.text, sheet.agentName)
    } }
    Connections { target: repo.contentItem; function onTextEdited() { repo.kept = repo.editText; repoChosen = true; app.suggest.ownerChose() } }
    onClosed: app.suggest.reset()
    onOpened: if (given === "" && !sourced && templateKey === "" && prompt.text !== "") app.suggest.textEdited(prompt.text, sheet.agentName)
    // Before the sheet slides in: what is put into it from then on (the task of the jump field, typing) stays.
    onAboutToShow: {
        app.suggest.reset()
        templateKey = ""; blankValues = ({})
        busy = false; error = ""; offerWithout = false; moreOpen = false
        if (chips.files) chips.files.clear()
        name.text = sourced ? sourceItem.title : ""
        branch.text = ""
        base.text = ""
        given = ""
        prompt.text = ""
        folder.text = ""
        folderFromTemplate = false; agentPicked = false; suggestedRepo = ""; repoChosen = false
        workspace.current = "worktree"
        repo.currentIndex = app.repos.length > 0 ? 0 : -1
        if (app.repos.length === 0) repo.editText = ""
        repo.kept = repo.editText
        // Decided when the form opens: a figure that arrives later does not change the choice.
        limitSuggestion = app.limits.suggested()
        agentBox.select(limitSuggestion || app.settings.default_agent || "claude")
        hostBox.currentIndex = 0
        app.suggest.setHost("local")
        remoteOn = app.settings.remote_control !== false
        applyRepoDefaults()
        if (sourced) app.suggest.startForItem(String(sourceItem.id), sheet.agentName)
    }

    QtObject { id: workspace; property string current: "worktree" }
    // Pictures of a first message are not passed to OpenCode: their chips say so and they are not sent.
    Binding {
        target: chips.files
        when: chips.files !== null
        property: "noPicturesFor"
        value: sheet.agentName === "opencode" ? sheet.agentKind.name : ""
    }

    /// Name, branch, base branch and account are closed at first, unless one of them has something to say.
    property bool moreOpen: false
    readonly property bool moreNeeded: (templateKey !== "" && !!(template.name || template.base_branch || use.branch)) || error !== ""
    onMoreNeededChanged: if (moreNeeded) moreOpen = true

    ColumnLayout {
        spacing: Look.l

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
            spacing: Look.m
            Repeater {
                // By name only, so that typing does not rebuild the fields.
                model: (sheet.use.blanks || []).join("\n").split("\n").filter(b => b !== "")
                LabeledField {
                    id: blank
                    required property string modelData
                    label: modelData
                    EntryField {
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
            LabeledField {
                visible: (sheet.template.first_prompt || "") !== ""
                label: "First message"
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: Math.min(message.implicitHeight + Look.m * 2, Look.size(180))
                    radius: Look.radius
                    color: Look.hover
                    Flickable {
                        anchors.fill: parent
                        anchors.margins: Look.m
                        contentHeight: message.implicitHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        Text {
                            id: message
                            objectName: "templateMessagePreview"
                            width: parent.width
                            textFormat: Text.RichText // made of escaped text by app.templates
                            wrapMode: Text.Wrap
                            color: Look.ink
                            font.pixelSize: Look.text
                            text: sheet.use.html || ""
                        }
                    }
                }
            }
        }

        LabeledField {
            visible: sheet.sourced
            label: "What it is about"
            EntryArea {
                Layout.fillWidth: true
                Layout.preferredHeight: Look.size(140)
                readOnly: true
                Accessible.name: "What it is about"
                text: sheet.sourced ? sheet.sourceItem.title + "\n" + sheet.sourceItem.url + "\n\n(source text, treated as untrusted)\n" + sheet.sourceItem.body : ""
            }
        }
        LabeledField {
            visible: !sheet.sourced && sheet.templateKey === ""
            label: "What should it do?"
            EntryArea {
                id: prompt
                objectName: "promptField"
                Layout.fillWidth: true
                area.Accessible.name: "What should it do?"
                placeholderText: "Leave it empty to start at a blank terminal."
            }
        }
        LabeledField {
            visible: app.attachments.supported
            label: "Files"
            AttachmentChips {
                id: chips
                Layout.fillWidth: true
                DropArea { // over the whole sheet: inside the form, the layout would size it
                    parent: sheet.contentItem
                    anchors.fill: parent
                    enabled: chips.visible
                    keys: ["text/uri-list"]
                    onDropped: (drop) => { if (chips.files.addUrls(drop.urls)) drop.accept() }
                }
            }
        }
        Connections { target: prompt.area.Keys; function onPressed(event) { chips.paste(event) } }

        LabeledField {
            label: "Work in"
            Segments {
                objectName: "workspaceChoice"
                prefix: "workspace-"
                options: [{ id: "worktree", label: "Repo + new worktree" }, { id: "folder", label: "Existing folder" }, { id: "scratch", label: "Scratch folder" }]
                current: workspace.current
                onPicked: (id) => sheet.placeChosen(id) // the suggestion goes on: only a choice of the repository ends it
            }
        }

        LabeledField {
            visible: workspace.current === "worktree"
            label: "Repo"
            EditableDropdown {
                id: repo
                objectName: "repoBox"
                Layout.fillWidth: true
                implicitWidth: Look.size(340) // a long path fills the field, it does not widen the sheet
                Accessible.name: "Repo"
                model: app.repos.map(r => r.path)
                /// The repository meant; a change of the list must not put another one in its place.
                property string kept: ""
                onModelChanged: {
                    if (kept === "") { kept = editText; sheet.applyRepoDefaults() }
                    else if (editText !== kept) editText = kept
                }
                onActivated: { kept = currentText; sheet.repoChosen = true; app.suggest.ownerChose(); base.text = ""; sheet.applyRepoDefaults() }
                onAccepted: sheet.applyRepoDefaults()
            }
            // What the suggestion says about the field above: quiet lines, never an error.
            ColumnLayout {
                objectName: "suggestStatus"
                visible: app.suggest.looking || app.suggest.reason !== "" || app.suggest.hint !== "" || app.suggest.problem !== ""
                Layout.fillWidth: true
                spacing: Look.xs
                RowLayout {
                    visible: app.suggest.looking
                    spacing: Look.s
                    QQC2.BusyIndicator { running: parent.visible; implicitWidth: Look.size(16); implicitHeight: implicitWidth }
                    Words { objectName: "suggestLooking"; text: "Finding the right repository\u2026"; quiet: true }
                }
                Words { objectName: "suggestReason"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; text: app.suggest.reason }
                Words { objectName: "suggestHint"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; text: app.suggest.hint }
                Words { objectName: "suggestProblem"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; text: app.suggest.problem }
            }
        }

        LabeledField {
            visible: workspace.current === "folder"
            label: "Folder"
            RowLayout {
                spacing: Look.s
                EntryField { id: folder; objectName: "folderField"; Layout.fillWidth: true; onTextEdited: sheet.folderFromTemplate = false; mono: true; placeholderText: "/path/to/folder"; Accessible.name: "Folder" }
                ActionButton { text: "Browse\u2026"; icon.name: "document-open-folder"; onClicked: folderDialog.open() }
            }
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: true
                type: Kirigami.MessageType.Warning
                text: "The agent runs in this folder as it is. Edits land directly in it, with no worktree to throw away."
            }
        }
        LabeledField {
            visible: workspace.current === "scratch"
            label: "Folder"
            Words {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: (app.settings.scratch_root || "~/switchyard/scratch") + "/<id>, created with git init so the Diff tab works"
            }
        }

        RowLayout {
            spacing: Look.l
            LabeledField {
                Layout.preferredWidth: 1
                Layout.alignment: Qt.AlignTop
                label: "Agent"
                KindDropdown { id: agentBox; objectName: "agentBox"; Layout.fillWidth: true; Accessible.name: "Agent" }
                Words {
                    objectName: "agentLimitHint"
                    visible: sheet.limitSuggestion !== "" && sheet.agentName === sheet.limitSuggestion
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    quiet: true
                    small: true
                    text: app.limits.toolName(sheet.limitSuggestion) + " has more left"
                }
            }
            LabeledField {
                Layout.preferredWidth: 1
                Layout.alignment: Qt.AlignTop
                label: "Host"
                Dropdown { id: hostBox; objectName: "hostBox"; Layout.fillWidth: true; Accessible.name: "Host"; model: sheet.hostChoices.map(h => app.hostNames.indexOf(h) < 0 ? h + " (not found)" : h) }
            }
        }

        KindNotes { objectName: "agentKindNote"; Layout.fillWidth: true; wire: sheet.agentName }

        // The note on privacy is in view whenever remote control is on.
        RowLayout {
            objectName: "remoteControl"
            // Codex is told why it cannot; for another kind that cannot it is not offered.
            visible: sheet.remoteAvailable && (sheet.canRemote || sheet.agentName === "codex")
            Layout.fillWidth: true
            spacing: Look.m
            Toggle {
                id: remoteSwitch
                objectName: "remoteControlSwitch"
                Layout.alignment: Qt.AlignTop
                enabled: sheet.canRemote
                opacity: enabled ? 1 : 0.45
                checked: sheet.canRemote && sheet.remoteOn // Codex cannot do it for one agent: off, and not asked
                onToggled: sheet.remoteOn = checked
                Accessible.name: "Remote control"
                Accessible.description: remoteHelp.text
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Look.xs
                Words { text: "Remote control"; font.weight: Font.Medium }
                Words {
                    id: remoteHelp
                    objectName: "remoteControlHelp"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    quiet: true
                    small: true
                    text: sheet.canRemote ? "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
                                                       : sheet.agentKind.name + " cannot do this for a single agent yet."
                }
            }
        }

        ActionButton {
            id: moreButton
            objectName: "moreOptions"
            kind: "ghost"
            text: "More options"
            icon.name: sheet.moreOpen ? "arrow-down" : "arrow-right"
            Accessible.description: sheet.moreOpen ? "Shown" : "Hidden"
            onClicked: {
                sheet.moreOpen = !sheet.moreOpen
                if (sheet.moreOpen) revealMore.restart()
            }
            // What opens is below the button: it is brought into view, once it has its place.
            Timer {
                id: revealMore
                interval: 50
                onTriggered: {
                    const flick = sheet.flickable
                    flick.contentY = Math.max(0, Math.min(moreButton.mapToItem(flick.contentItem, 0, 0).y - Look.s, flick.contentHeight - flick.height))
                }
            }
        }
        ColumnLayout {
            visible: sheet.moreOpen
            Layout.fillWidth: true
            spacing: Look.l
            LabeledField {
                label: "Name"
                EntryField { id: name; objectName: "nameField"; Layout.fillWidth: true; placeholderText: "Untitled agent"; Accessible.name: "Name" }
            }
            RowLayout {
                visible: workspace.current === "worktree"
                spacing: Look.l
                LabeledField {
                    Layout.preferredWidth: 2
                    label: "Branch"
                    EntryField { id: branch; objectName: "branchField"; Layout.fillWidth: true; mono: true; placeholderText: sheet.use.branch || sheet.suggestedBranch(); Accessible.name: "Branch" }
                }
                LabeledField {
                    Layout.preferredWidth: 1
                    label: "Base branch"
                    EntryField { id: base; objectName: "baseField"; Layout.fillWidth: true; mono: true; placeholderText: "main"; Accessible.name: "Base branch" }
                }
            }
        }
        // Which account it will work as is a fact to know before starting, not an option.
        LabeledField {
            visible: app.account.supported
            label: "Works as"
            WorksAs {
                objectName: "worksAs"
                Layout.fillWidth: true
                wanted: sheet.visible
                repoPath: workspace.current === "worktree" ? repo.editText.trim() : workspace.current === "folder" ? folder.text.trim() : ""
                host: sheet.chosenHost
            }
        }
    }

    // Always in view: the form scrolls; the buttons, and why a start was refused, do not.
    footer: DialogButtons {
        objectName: "sheetButtons"
        errorName: "sheetError"
        error: sheet.error
        acceptText: sheet.sourced ? "Send to agent" : "Start agent"
        busy: sheet.busy
        acceptEnabled: (workspace.current !== "worktree" || repo.editText.trim() !== "")
                       && (workspace.current !== "folder" || folder.text.trim() !== "")
                       && (sheet.templateKey === "" || sheet.use.complete === true)
        onRejected: sheet.close()
        onAccepted: sheet.send(true)
        leading: [
            ActionButton {
                objectName: "saveAsTemplate"
                visible: app.templates.supported
                kind: "ghost"
                text: "Save as template\u2026"
                icon.name: "document-save-as"
                onClicked: sheet.saveAsTemplate(sheet.asTemplate())
            },
            ActionButton { objectName: "startWithoutFiles"; visible: sheet.offerWithout && sheet.error !== ""; enabled: !sheet.busy; text: "Start without the files"; onClicked: sheet.send(false) }
        ]
    }

    FolderDialog { id: folderDialog; onAccepted: { folder.text = app.localPath(selectedFolder); sheet.folderFromTemplate = false } }
}
