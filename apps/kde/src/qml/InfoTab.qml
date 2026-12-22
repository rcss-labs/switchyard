import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Agent, host, branch, policy, overrides, credentials in use, tokens and cost, notes.
QQC2.ScrollView {
    id: tab
    property var agent: ({})
    readonly property var policy: {
        for (const p of app.policies) if (p.name === agent.policy) return p
        return null
    }
    property var draftOverrides: ({})
    property string saveMessage: ""
    property bool saveFailed: false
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

    function resetDraft() { draftOverrides = Object.assign({}, agent.overrides || {}); saveMessage = "" }
    function loadNotes() {
        if (!agent.id) return
        app.call("notes.list", { session_id: agent.id }, function(ok, r, m) { notesError = ok ? "" : m; if (ok) notes = r })
    }
    onAgentChanged: if (draftOverrides === undefined || lastId !== agent.id) { lastId = agent.id || ""; resetDraft(); loadNotes(); loadSeenExtensions() }
    property string lastId: ""
    Component.onCompleted: { resetDraft(); loadNotes(); loadSeenExtensions() }

    function ruleFor(cap) { return policy && policy.rules ? policy.rules[cap] : null }
    function locked(cap) { const r = ruleFor(cap); return r ? r.approvable === false : false }

    ColumnLayout {
        width: tab.availableWidth
        spacing: Kirigami.Units.largeSpacing

        Kirigami.FormLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Agent:"; text: tab.agent.agent === "codex" ? "Codex" : "Claude Code" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Host:"; text: tab.agent.host || "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Workspace:"; text: tab.agent.workspaceKind === "worktree" ? "Repo worktree" : tab.agent.workspaceKind === "folder" ? "Existing folder" : "Scratch folder" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Path:"; text: tab.agent.path || ""; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.maximumWidth: Kirigami.Units.gridUnit * 36 }
            ColumnLayout {
                objectName: "extraFolders"
                visible: !!tab.agent.extraFolders && tab.agent.extraFolders.length > 0
                Kirigami.FormData.label: "Other folders:"
                Kirigami.FormData.labelAlignment: Qt.AlignTop
                Repeater {
                    model: tab.agent.extraFolders || []
                    QQC2.Label { required property string modelData; textFormat: Text.PlainText; text: modelData; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.maximumWidth: Kirigami.Units.gridUnit * 36 }
                }
            }
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.repoPath; Kirigami.FormData.label: "Repo:"; text: tab.agent.repoPath || ""; font.family: "monospace" }
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.branch; Kirigami.FormData.label: "Branch:"; text: (tab.agent.branch || "") + (tab.agent.baseBranch ? " (base " + tab.agent.baseBranch + ")" : ""); font.family: "monospace" }
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.graduatedTo; Kirigami.FormData.label: "Graduated to:"; text: tab.agent.graduatedTo || ""; font.family: "monospace" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Policy:"; text: tab.agent.policy || "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Source:"; text: tab.agent.sourceItemId ? tab.agent.sourceTitle : "Manual" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Started:"; text: app.formatTime(tab.agent.createdAt) }
            QQC2.Label { textFormat: Text.PlainText; visible: !!tab.agent.endedAt && tab.agent.endedAt.toString() !== ""; Kirigami.FormData.label: "Ended:"; text: app.formatTime(tab.agent.endedAt) }

            Kirigami.Separator { Kirigami.FormData.isSection: true; Kirigami.FormData.label: "Tokens and cost" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Input / output:"; text: app.formatTokens(tab.agent.usage ? tab.agent.usage.inputTokens : 0) + " / " + app.formatTokens(tab.agent.usage ? tab.agent.usage.outputTokens : 0) }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Cache read / write:"; text: app.formatTokens(tab.agent.usage ? tab.agent.usage.cacheReadTokens : 0) + " / " + app.formatTokens(tab.agent.usage ? tab.agent.usage.cacheWriteTokens : 0) }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Estimated cost:"; text: "$" + (tab.agent.usage ? tab.agent.usage.costUsd.toFixed(2) : "0.00") }

            Kirigami.Separator { Kirigami.FormData.isSection: true; Kirigami.FormData.label: "Credentials in use" }
            QQC2.Label {
                textFormat: Text.PlainText
                Kirigami.FormData.label: "Bindings:"
                text: tab.policy && tab.policy.credential_bindings && tab.policy.credential_bindings.length > 0 ? tab.policy.credential_bindings.join(", ") : "None granted by this policy"
                wrapMode: Text.Wrap
            }
        }

        KnownGaps {
            objectName: "infoKnownGaps"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            gaps: tab.agent.knownGaps
        }
        KnownGaps {
            objectName: "infoOutsidePolicy"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            iconName: "dialog-warning"
            heading: "Runs outside the policy"
            hint: "This project's hooks, MCP servers and settings run with your access. The policy does not gate them."
            mono: true
            gaps: tab.agent.outsidePolicy
        }
        KnownGaps {
            objectName: "infoUnreviewable"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            iconName: "dialog-error"
            heading: "Files that cannot be reviewed"
            hint: "Switchyard cannot show these project files, so it does not trust them."
            mono: true
            gaps: tab.agent.unreviewableFiles
        }
        RowLayout {
            objectName: "infoLfsRow"
            visible: tab.agent.usesLfs === true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            Kirigami.Icon { source: "dialog-information"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth; opacity: 0.7 }
            QQC2.Label {
                objectName: "infoLfs"
                visible: tab.agent.usesLfs === true
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                opacity: 0.75
                text: "This repository uses Git LFS. Large files are small placeholder files in this workspace, because no LFS filter runs."
            }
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

        Kirigami.Heading { level: 4; text: "Overrides for this agent"; Layout.leftMargin: Kirigami.Units.largeSpacing }
        QQC2.Label {
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.75
            text: "Overrides can only loosen what admin settings mark as approvable. Locked rows cannot be changed here."
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: tab.policy === null
            type: Kirigami.MessageType.Warning
            text: app.plainText("Policy \"" + tab.agent.policy + "\" is not in the policy list, so its rules cannot be shown.")
        }
        GridLayout {
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            columns: 3
            columnSpacing: Kirigami.Units.largeSpacing
            visible: tab.policy !== null
            Repeater {
                model: app.capabilities()
                delegate: RowLayout {
                    required property var modelData
                    Layout.columnSpan: 3
                    Layout.fillWidth: true
                    readonly property var rule: tab.ruleFor(modelData.id)
                    QQC2.Label { textFormat: Text.PlainText; text: modelData.label; Layout.fillWidth: true; elide: Text.ElideRight }
                    QQC2.Label { textFormat: Text.PlainText; text: "policy: " + (rule ? rule.mode : "ask"); opacity: 0.7; Layout.preferredWidth: Kirigami.Units.gridUnit * 7 }
                    QQC2.ComboBox {
                        id: combo
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 9
                        enabled: !tab.locked(modelData.id)
                        model: ["inherit", "allow", "ask", "block"]
                        currentIndex: Math.max(0, model.indexOf(tab.draftOverrides[modelData.id] || "inherit"))
                        onActivated: {
                            const next = Object.assign({}, tab.draftOverrides)
                            if (currentText === "inherit") delete next[modelData.id]; else next[modelData.id] = currentText
                            tab.draftOverrides = next
                        }
                        Accessible.name: modelData.label + " override"
                    }
                    Kirigami.Icon { visible: tab.locked(modelData.id); source: "object-locked"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth; QQC2.ToolTip.text: "Locked by admin settings"; QQC2.ToolTip.visible: lockHover.hovered; HoverHandler { id: lockHover } }
                    Item { visible: !tab.locked(modelData.id); implicitWidth: Kirigami.Units.iconSizes.small }
                }
            }
        }
        RowLayout {
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: tab.policy !== null
            PrimaryButton {
                text: "Save overrides"
                onClicked: app.call("sessions.set_overrides", { id: tab.agent.id, overrides: tab.draftOverrides }, function(ok, r, m) {
                    tab.saveFailed = !ok
                    tab.saveMessage = ok ? "Overrides saved" : m
                })
            }
            QQC2.Button { text: "Reset"; onClicked: tab.resetDraft() }
            QQC2.Label { textFormat: Text.PlainText; text: tab.saveMessage; color: tab.saveFailed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor }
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
