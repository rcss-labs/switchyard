import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Branch or folder and source first; then agent, host, tokens and cost, skills, notes.
QQC2.ScrollView {
    id: tab
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
    property var agent: ({})
    signal linkRequested()
    property var notes: []
    property string notesError: ""
    property string exportMessage: ""
    property var seenExtensions: []      // what this agent sees (extensions.list with session_id)
    property string seenError: ""
    function loadSeenExtensions() {
        if (!agent.id || agent.notYetReason) return // Core reads the skills of this computer only
        const id = agent.id
        app.call("extensions.list", { session_id: id }, function(ok, r, m) {
            if (tab.agent.id !== id) return
            seenError = ok ? "" : (m || "")
            if (ok) seenExtensions = r
        })
    }
    Connections { target: app; function onExtensionsChanged() { tab.loadSeenExtensions() } }

    function loadNotes() {
        if (!agent.id) return
        app.call("notes.list", { session_id: agent.id }, function(ok, r, m) { notesError = ok ? "" : m; if (ok) notes = r })
    }
    onAgentChanged: if (lastId !== agent.id) { lastId = agent.id || ""; loadNotes(); loadSeenExtensions() }
    property string lastId: ""
    Component.onCompleted: { loadNotes(); loadSeenExtensions() }


    component Name: Words {
        quiet: true
        Layout.preferredWidth: Look.size(120)
        Layout.maximumWidth: Look.size(120)
        Layout.alignment: Qt.AlignTop
        wrapMode: Text.Wrap
    }
    component Value: Words { wrapMode: Text.WrapAtWordBoundaryOrAnywhere; Layout.fillWidth: true; Layout.minimumWidth: 0 }
    component Mono: Value { font.family: "monospace"; font.pixelSize: Look.size(13) }
    component Heading: Words { font.weight: Font.DemiBold; font.pixelSize: Look.size(15); Layout.fillWidth: true; wrapMode: Text.Wrap; Layout.topMargin: Look.s }

    ColumnLayout {
        width: tab.availableWidth
        spacing: 0

        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Look.l
            spacing: Look.m

            ProgressList {
                Layout.fillWidth: true
                agent: tab.agent
            }

            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Look.m
                rowSpacing: Look.m
                // Where the work is and what it is for come first.
                Name { objectName: "infoBranchName"; visible: !!tab.agent.branch; text: "Branch" }
                Mono { objectName: "infoBranch"; visible: !!tab.agent.branch; text: (tab.agent.branch || "") + (tab.agent.baseBranch ? " (base " + tab.agent.baseBranch + ")" : "") }
                Name { visible: !tab.agent.branch; text: "Folder" }
                Mono { objectName: "infoFolder"; visible: !tab.agent.branch; text: tab.agent.path || "" }
                Name { text: "Source" }
                Value { text: tab.agent.sourceItemId ? tab.agent.sourceTitle : "Manual" }
                Item { visible: !!tab.agent.sourceLinkLabel; implicitHeight: 1 }
                ActionButton {
                    objectName: "infoSourceLink"
                    visible: !!tab.agent.sourceLinkLabel
                    text: app.plainText(tab.agent.sourceLinkLabel || "")
                    icon.name: "internet-services"
                    onClicked: app.openWebLink(tab.agent.sourceUrl)
                }
                // The pull request to follow, when Switchyard did not find it itself.
                Name { visible: app.pulls.supported; text: "Pull request"; Layout.alignment: Qt.AlignVCenter }
                EntryField {
                    id: pullAddress
                    visible: app.pulls.supported
                    objectName: "infoPullUrl"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    implicitWidth: 100
                    placeholderText: tab.agent.prUrl ? app.plainText(tab.agent.prUrl) : "https://github.com/owner/repo/pull/1"
                    Accessible.name: "Pull request address"
                    onAccepted: follow.clicked()
                }
                Item { visible: app.pulls.supported; implicitHeight: 1 }
                RowLayout {
                    visible: app.pulls.supported
                    spacing: Look.s
                    ActionButton {
                        id: follow
                        objectName: "infoPullFollow"
                        text: "Follow"
                        enabled: pullAddress.text.trim() !== ""
                        onClicked: if (enabled) app.pulls.setUrl(tab.agent.id, pullAddress.text)
                    }
                    ActionButton {
                        objectName: "infoPullForget"
                        kind: "ghost"
                        visible: !!tab.agent.prUrl
                        text: "Forget"
                        onClicked: app.pulls.setUrl(tab.agent.id, "")
                    }
                }
                Value {
                    objectName: "infoPullNote"
                    Layout.columnSpan: 2
                    visible: text !== ""
                    color: Look.toneInk("bad")
                    text: app.pulls.revision >= 0 ? app.pulls.noteOf(tab.agent.id || "") : ""
                }
                ActionButton {
                    objectName: "infoLinkButton"
                    Layout.columnSpan: 2
                    visible: !tab.agent.sourceItemId
                    text: "Link to ticket..."
                    icon.name: "insert-link"
                    onClicked: tab.linkRequested()
                }
                Rectangle { Layout.columnSpan: 2; Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
                Name { text: "Agent" }
                Value { objectName: "infoAgent"; text: app.kindByWire[tab.agent.agent] ? app.kindByWire[tab.agent.agent].name : tab.agent.agent || "" }
                Name { text: "Host" }
                Value { text: tab.agent.host || "" }
                Name { text: "Workspace" }
                Value { text: tab.agent.workspaceKind === "worktree" ? "Repo worktree" : tab.agent.workspaceKind === "folder" ? "Existing folder" : "Scratch folder" }
                Name { visible: !!tab.agent.branch; text: "Path" }
                Mono { visible: !!tab.agent.branch; text: tab.agent.path || "" } // without a branch, the folder above is the path
                Name { visible: !!tab.agent.repoPath; text: "Repo" }
                Mono { visible: !!tab.agent.repoPath; text: tab.agent.repoPath || "" }
                Name { visible: !!tab.agent.graduatedTo; text: "Graduated to" }
                Mono { visible: !!tab.agent.graduatedTo; text: tab.agent.graduatedTo || "" }
                Name { text: "Started" }
                Value { text: app.formatTime(tab.agent.createdAt) }
                Name { visible: ended.visible; text: "Ended" }
                Value { id: ended; objectName: "infoEnded"; visible: !!tab.agent.endedAt && !isNaN(tab.agent.endedAt.getTime()); text: app.formatTime(tab.agent.endedAt) }

                Heading { Layout.columnSpan: 2; text: "Tokens and cost" }
                Name { text: "Input / output" }
                Value { text: app.formatTokens(tab.agent.usage ? tab.agent.usage.inputTokens : 0) + " / " + app.formatTokens(tab.agent.usage ? tab.agent.usage.outputTokens : 0) }
                Name { text: "Cache read / write" }
                Value { text: app.formatTokens(tab.agent.usage ? tab.agent.usage.cacheReadTokens : 0) + " / " + app.formatTokens(tab.agent.usage ? tab.agent.usage.cacheWriteTokens : 0) }
                Name { text: "Estimated cost" }
                Value { text: "$" + (tab.agent.usage ? tab.agent.usage.costUsd.toFixed(2) : "0.00") + (tab.agent.agent === "opencode" ? ". As OpenCode counts it." : "") }
            }

            // The switch at a limit of this agent (docs/api.md "Switching the engine").
            AgentLimitChoice {
                objectName: "infoLimit"
                visible: app.engineSwitch.supported && !!tab.agent.id
                agent: tab.agent
            }

            Heading { text: "Skills and plugins this agent sees" }
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: !tab.agent.notYetReason && tab.seenError !== "" && app.extensionsSupported
                type: Kirigami.MessageType.Error
                text: app.plainText("Could not load them: " + tab.seenError)
                actions: Kirigami.Action { text: "Retry"; onTriggered: tab.loadSeenExtensions() }
            }
            Words {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                quiet: true
                objectName: "seenExtensionsNote"
                visible: !!tab.agent.notYetReason || !app.extensionsSupported || (tab.seenError === "" && tab.seenExtensions.length === 0)
                text: tab.agent.notYetReason ? tab.agent.notYetReason : app.extensionsSupported ? "None. Turn skills or plugins on under Skills & Plugins." : "This Switchyard Core does not report skills and plugins."
            }
            Flow {
                objectName: "seenExtensions"
                visible: !tab.agent.notYetReason
                Layout.fillWidth: true
                spacing: Look.s
                Repeater {
                    model: tab.seenExtensions
                    Chip { required property var modelData; text: modelData.name + (modelData.kind === "plugin" ? " (plugin)" : ""); iconName: modelData.kind === "plugin" ? "plugins" : "tools-wizard" }
                }
            }

            Heading { text: "Notes" }
            ActionButton {
                text: "Export to Obsidian"
                icon.name: "document-export"
                enabled: tab.notes.length > 0
                onClicked: app.call("notes.export", { session_id: tab.agent.id }, function(ok, r, m) { tab.exportMessage = ok ? "Exported to " + r.path : m; tab.loadNotes() })
            }
            Value { visible: text !== ""; text: tab.exportMessage }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: tab.notesError !== ""; type: Kirigami.MessageType.Error; text: app.plainText("Could not load notes: " + tab.notesError) }
            Value {
                visible: tab.notes.length === 0 && tab.notesError === ""
                quiet: true
                text: "No plan, decision or summary notes yet."
            }
            Repeater {
                model: tab.notes
                delegate: Rectangle {
                    id: note
                    required property var modelData
                    Layout.fillWidth: true
                    implicitHeight: nc.implicitHeight + Look.m * 2
                    radius: Look.cardRadius
                    color: Look.card
                    border.color: Look.line
                    ColumnLayout {
                        id: nc
                        x: Look.m
                        y: Look.m
                        width: parent.width - Look.m * 2
                        spacing: Look.s
                        RowLayout {
                            spacing: Look.s
                            Pill { text: note.modelData.kind }
                            Words { text: note.modelData.exported ? "Exported" : "Not exported"; quiet: true; Layout.fillWidth: true }
                        }
                        // Written by an agent: the safe path, which loads no remote picture and shows no HTML.
                        MarkdownView { markdown: note.modelData.body; Layout.fillWidth: true; padding: 0 }
                    }
                }
            }
        }
    }
}
