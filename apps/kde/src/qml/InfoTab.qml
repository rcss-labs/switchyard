import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Branch or folder and source first; then agent, host, tokens and cost, skills, notes.
QQC2.ScrollView {
    id: tab
    contentWidth: availableWidth // nothing here scrolls sideways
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


    ColumnLayout {
        width: tab.availableWidth
        spacing: Kirigami.Units.largeSpacing

        ProgressList {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            Layout.bottomMargin: 0
            agent: tab.agent
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            // Where the work is and what it is for come first.
            QQC2.Label { objectName: "infoBranch"; textFormat: Text.PlainText; visible: !!tab.agent.branch; Kirigami.FormData.label: "Branch:"; text: (tab.agent.branch || "") + (tab.agent.baseBranch ? " (base " + tab.agent.baseBranch + ")" : ""); font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
            QQC2.Label { objectName: "infoFolder"; textFormat: Text.PlainText; visible: !tab.agent.branch; Kirigami.FormData.label: "Folder:"; text: tab.agent.path || ""; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Source:"; text: tab.agent.sourceItemId ? tab.agent.sourceTitle : "Manual"; wrapMode: Text.Wrap; Layout.fillWidth: true }
            QQC2.Button {
                objectName: "infoSourceLink"
                visible: !!tab.agent.sourceLinkLabel
                text: app.plainText(tab.agent.sourceLinkLabel || "")
                icon.name: "internet-services"
                onClicked: app.openWebLink(tab.agent.sourceUrl)
            }
            // The pull request to follow, when Switchyard did not find it itself.
            RowLayout {
                visible: app.pulls.supported
                Kirigami.FormData.label: "Pull request:"
                Layout.fillWidth: true
                QQC2.TextField {
                    id: pullAddress
                    objectName: "infoPullUrl"
                    Layout.fillWidth: true
                    placeholderText: tab.agent.prUrl ? app.plainText(tab.agent.prUrl) : "https://github.com/owner/repo/pull/1"
                    onAccepted: follow.clicked()
                }
                QQC2.Button {
                    id: follow
                    objectName: "infoPullFollow"
                    text: "Follow"
                    enabled: pullAddress.text.trim() !== ""
                    onClicked: if (enabled) app.pulls.setUrl(tab.agent.id, pullAddress.text)
                }
                QQC2.Button {
                    objectName: "infoPullForget"
                    visible: !!tab.agent.prUrl
                    text: "Forget"
                    onClicked: app.pulls.setUrl(tab.agent.id, "")
                }
            }
            QQC2.Label {
                objectName: "infoPullNote"
                visible: text !== ""
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Kirigami.Theme.negativeTextColor
                text: app.pulls.revision >= 0 ? app.pulls.noteOf(tab.agent.id || "") : ""
            }
            QQC2.Button {
                objectName: "infoLinkButton"
                visible: !tab.agent.sourceItemId
                text: "Link to ticket..."
                icon.name: "insert-link"
                onClicked: tab.linkRequested()
            }
            Kirigami.Separator { Kirigami.FormData.isSection: true }
            QQC2.Label { objectName: "infoAgent"; textFormat: Text.PlainText; Kirigami.FormData.label: "Agent:"; text: tab.agent.agent === "codex" ? "Codex" : "Claude Code" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Host:"; text: tab.agent.host || "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Workspace:"; text: tab.agent.workspaceKind === "worktree" ? "Repo worktree" : tab.agent.workspaceKind === "folder" ? "Existing folder" : "Scratch folder" }
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.branch; Kirigami.FormData.label: "Path:"; text: tab.agent.path || ""; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true } // without a branch, the folder above is the path
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.repoPath; Kirigami.FormData.label: "Repo:"; text: tab.agent.repoPath || ""; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.graduatedTo; Kirigami.FormData.label: "Graduated to:"; text: tab.agent.graduatedTo || ""; font.family: "monospace" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Started:"; text: app.formatTime(tab.agent.createdAt) }
            QQC2.Label { objectName: "infoEnded"; textFormat: Text.PlainText; visible: !!tab.agent.endedAt && !isNaN(tab.agent.endedAt.getTime()); Kirigami.FormData.label: "Ended:"; text: app.formatTime(tab.agent.endedAt) }

            Kirigami.Separator { Kirigami.FormData.isSection: true; Kirigami.FormData.label: "Tokens and cost" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Input / output:"; text: app.formatTokens(tab.agent.usage ? tab.agent.usage.inputTokens : 0) + " / " + app.formatTokens(tab.agent.usage ? tab.agent.usage.outputTokens : 0) }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Cache read / write:"; text: app.formatTokens(tab.agent.usage ? tab.agent.usage.cacheReadTokens : 0) + " / " + app.formatTokens(tab.agent.usage ? tab.agent.usage.cacheWriteTokens : 0) }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Estimated cost:"; text: "$" + (tab.agent.usage ? tab.agent.usage.costUsd.toFixed(2) : "0.00") }
        }

        Kirigami.Heading { level: 4; text: "Skills and plugins this agent sees"; Layout.leftMargin: Kirigami.Units.largeSpacing }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: !tab.agent.notYetReason && tab.seenError !== "" && app.extensionsSupported
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load them: " + tab.seenError)
            actions: Kirigami.Action { text: "Retry"; onTriggered: tab.loadSeenExtensions() }
        }
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.leftMargin: Kirigami.Units.largeSpacing
            objectName: "seenExtensionsNote"
            visible: !!tab.agent.notYetReason || !app.extensionsSupported || (tab.seenError === "" && tab.seenExtensions.length === 0)
            opacity: 0.7
            text: tab.agent.notYetReason ? tab.agent.notYetReason : app.extensionsSupported ? "None. Turn skills or plugins on under Skills & Plugins." : "This Switchyard Core does not report skills and plugins."
        }
        Flow {
            objectName: "seenExtensions"
            visible: !tab.agent.notYetReason
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: tab.seenExtensions
                Chip { required property var modelData; text: modelData.name + (modelData.kind === "plugin" ? " (plugin)" : ""); iconName: modelData.kind === "plugin" ? "plugins" : "tools-wizard" }
            }
        }

        Kirigami.Heading { level: 4; text: "Notes"; Layout.leftMargin: Kirigami.Units.largeSpacing }
        RowLayout {
            Layout.leftMargin: Kirigami.Units.largeSpacing
            QQC2.Button {
                text: "Export to Obsidian"
                icon.name: "document-export"
                enabled: tab.notes.length > 0
                onClicked: app.call("notes.export", { session_id: tab.agent.id }, function(ok, r, m) { tab.exportMessage = ok ? "Exported to " + r.path : m; tab.loadNotes() })
            }
            QQC2.Label { textFormat: Text.PlainText; text: tab.exportMessage; wrapMode: Text.Wrap; Layout.fillWidth: true }
        }
        Kirigami.InlineMessage { Layout.fillWidth: true; visible: tab.notesError !== ""; type: Kirigami.MessageType.Error; text: app.plainText("Could not load notes: " + tab.notesError) }
        QQC2.Label {
            Layout.leftMargin: Kirigami.Units.largeSpacing
            visible: tab.notes.length === 0 && tab.notesError === ""
            opacity: 0.7
            text: "No plan, decision or summary notes yet."
        }
        Repeater {
            model: tab.notes
            delegate: Rectangle {
                required property var modelData
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                implicitHeight: nc.implicitHeight + Kirigami.Units.largeSpacing * 2
                radius: Kirigami.Units.cornerRadius
                color: Kirigami.Theme.alternateBackgroundColor
                ColumnLayout {
                    id: nc
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
                    RowLayout {
                        Chip { text: modelData.kind }
                        QQC2.Label { textFormat: Text.PlainText; text: modelData.exported ? "Exported" : "Not exported"; opacity: 0.7; Layout.fillWidth: true }
                    }
                    QQC2.Label { text: modelData.body; wrapMode: Text.Wrap; Layout.fillWidth: true; textFormat: Text.MarkdownText }
                }
            }
        }
        Item { implicitHeight: Kirigami.Units.largeSpacing }
    }
}
