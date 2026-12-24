import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "General"
    saveName: "generalSave"
    function fill(settings) {
        poll.value = settings.poll_interval_seconds || 120
        agent.currentIndex = Math.max(0, ["claude", "codex"].indexOf(settings.default_agent || "claude"))
        remoteControl.checked = settings.remote_control !== false
        scratch.text = settings.scratch_root || ""
        graduate.text = settings.graduate_root || ""
        checkUpdates.checked = settings.check_for_updates !== false
        suggestWorkspace.checked = settings.suggest_workspace !== false
        ticketCheck.checked = settings.ticket_check !== false
        teachSuggestions.checked = settings.teach_suggestions !== false
        noticeCircles.checked = settings.notice_circles !== false
        limitNotices.checked = settings.limit_notices !== false
        continueAfterLimit.checked = settings.continue_after_limit === true
        suggestByLimits.checked = settings.suggest_agent_by_limits === true
        insight.fill(settings)
        planReports.checked = settings.plan_reports !== false
    }
    // A Core without remote_control is not given one: saving keeps every field Core sent.
    function collect() {
        return Object.assign({
            poll_interval_seconds: poll.value, default_agent: agent.currentIndex === 1 ? "codex" : "claude",
            scratch_root: scratch.text, graduate_root: graduate.text, check_for_updates: checkUpdates.checked, suggest_workspace: suggestWorkspace.checked },
            app.settings.remote_control !== undefined ? { remote_control: remoteControl.checked } : {},
            app.ticketCheck.supported ? { ticket_check: ticketCheck.checked } : {},
            app.teach.supported ? { teach_suggestions: teachSuggestions.checked } : {},
            app.circles.supported ? { notice_circles: noticeCircles.checked } : {},
            app.limits.supported ? { limit_notices: limitNotices.checked, continue_after_limit: continueAfterLimit.checked,
                                     suggest_agent_by_limits: suggestByLimits.checked } : {},
            app.plan.supported ? { plan_reports: planReports.checked } : {},
            insight.collect())
    }
    function load() { keepingEdits(fill, collect) }
    // Kept apart from load(): configChanged fires for unrelated loads and must not wipe a path being typed.
    property var programs: ({ claude_path: "", codex_path: "" })
    function loadPrograms() {
        const stored = { claude_path: app.settings.claude_path || "", codex_path: app.settings.codex_path || "" }
        if (claudeProgram.text === programs.claude_path) claudeProgram.text = stored.claude_path
        if (codexProgram.text === programs.codex_path) codexProgram.text = stored.codex_path
        programs = stored
    }
    // The first lookup can take seconds, so ask when the pane is shown, not at start-up.
    onVisibleChanged: if (visible) { app.refreshPrograms(); app.search.loadStatus(); app.plan.readOnce() }
    Component.onCompleted: { load(); loadPrograms(); if (visible) app.refreshPrograms() }
    Connections { target: app; function onSettingsChanged() { pane.loadPrograms(); pane.load() } function onConfigChanged() { pane.load() } }
    onSaveRequested: saveSettings(Object.assign(collect(), { claude_path: claudeProgram.text.trim(), codex_path: codexProgram.text.trim() }))

    // Two columns when there is room, one when there is not.
    GridLayout {
        Layout.fillWidth: true
        columns: pane.width >= Kirigami.Units.gridUnit * 56 ? 2 : 1
        columnSpacing: Kirigami.Units.largeSpacing
        rowSpacing: Kirigami.Units.largeSpacing

        ColumnLayout {
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            Layout.alignment: Qt.AlignTop
            spacing: Kirigami.Units.largeSpacing
            Panel {
                title: "Appearance"
                Layout.fillWidth: true
                Kirigami.FormLayout {
                    Layout.fillWidth: true
                    // Applied at once and kept by the app, not by Core: there is nothing to save.
                    RowLayout {
                        objectName: "themeChoice"
                        Kirigami.FormData.label: "Theme:"
                        spacing: 0
                        Repeater {
                            model: [{ id: "system", label: "System" }, { id: "light", label: "Light" }, { id: "dark", label: "Dark" }]
                            QQC2.Button {
                                required property var modelData
                                objectName: "theme-" + modelData.id
                                text: modelData.label
                                checkable: true
                                autoExclusive: true
                                checked: app.theme === modelData.id
                                onClicked: app.theme = modelData.id
                                Accessible.description: modelData.id === "system" ? "Follow the desktop's colour scheme" : "Use Breeze " + modelData.label
                            }
                        }
                    }
                    QQC2.Label {
                        textFormat: Text.PlainText
                        objectName: "themeError"
                        visible: app.themeError !== ""
                        Layout.maximumWidth: Kirigami.Units.gridUnit * 24
                        wrapMode: Text.Wrap
                        color: Kirigami.Theme.negativeTextColor
                        text: app.themeError
                    }
                }
            }
            Panel {
                title: "Workspaces and agents"
                objectName: "workspacesPanel"
                id: workspaces
                /// What an explanation may take: the panel is narrower than a comfortable line between one and two columns.
                readonly property real noteWidth: Math.min(Kirigami.Units.gridUnit * 30, width - Kirigami.Units.largeSpacing * 4)
                Layout.fillWidth: true
                Kirigami.FormLayout {
                    Layout.fillWidth: true
        QQC2.SpinBox { id: poll; objectName: "settingPoll"; Kirigami.FormData.label: "Check sources every (seconds):"; from: 30; to: 3600; stepSize: 30; editable: true }
        QQC2.ComboBox { id: agent; Kirigami.FormData.label: "Default agent:"; model: ["claude", "codex"]; displayText: currentIndex === 1 ? "Codex" : "Claude Code" }
        QQC2.CheckBox {
            id: remoteControl
            objectName: "remoteControlSetting"
            visible: app.settings.remote_control !== undefined // an older Core does not have the setting
            text: "Remote control for new Claude Code agents"
            Accessible.description: "Follow and steer the agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
        }
        QQC2.CheckBox {
            id: suggestWorkspace
            objectName: "suggestWorkspaceBox"
            Kirigami.FormData.label: "New agents:"
            text: "Suggest the repository an agent needs"
            Accessible.description: "Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex"
        }
        QQC2.Label {
            objectName: "suggestWorkspaceNote"
            textFormat: Text.PlainText
            Layout.maximumWidth: workspaces.noteWidth
            wrapMode: Text.Wrap
            opacity: 0.8
            text: "Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex"
        }
        QQC2.CheckBox {
            id: ticketCheck
            objectName: "ticketCheckBox"
            visible: app.ticketCheck.supported
            Kirigami.FormData.label: "Inbox:"
            text: "Check whether a ticket is ready for an agent"
        }
        QQC2.Label {
            objectName: "ticketCheckNote"
            visible: ticketCheck.visible
            textFormat: Text.PlainText
            Layout.maximumWidth: workspaces.noteWidth
            wrapMode: Text.Wrap
            opacity: 0.8
            text: "Sends the text of a ticket you open, with its comments, to Claude Code or Codex through your own login."
        }
        QQC2.CheckBox {
            id: planReports
            objectName: "planReportsBox"
            visible: app.plan.supported
            Kirigami.FormData.label: "Plan:"
            text: "Let agents state their plan"
        }
        QQC2.Label {
            objectName: "planTaughtText"
            visible: planReports.visible && text !== ""
            textFormat: Text.PlainText
            Layout.maximumWidth: workspaces.noteWidth
            wrapMode: Text.Wrap
            opacity: 0.8
            text: app.plan.taughtText
        }
        QQC2.CheckBox {
            id: teachSuggestions
            objectName: "teachSuggestionsBox"
            visible: app.teach.supported
            text: "Look each week for what agents should know"
        }
        QQC2.CheckBox {
            id: noticeCircles
            objectName: "noticeCirclesBox"
            visible: app.circles.supported
            Kirigami.FormData.label: "Watching:"
            text: "Notify when an agent seems to go in circles"
            Accessible.description: "Off: the bar is shown all the same. Nothing ever stops an agent."
        }
        QQC2.Label { objectName: "noticeCirclesNote"; visible: noticeCircles.visible; textFormat: Text.PlainText; Layout.maximumWidth: workspaces.noteWidth; wrapMode: Text.Wrap; opacity: 0.8; text: "Off: the bar is shown all the same. Nothing ever stops an agent." }
        QQC2.CheckBox { id: limitNotices; objectName: "limitNoticesBox"; visible: app.limits.supported; text: "Notify about the limits of the plans" }
        QQC2.CheckBox { id: continueAfterLimit; objectName: "continueAfterLimitBox"; visible: app.limits.supported; text: "Continue by itself when the limit resets" }
        QQC2.Label { objectName: "continueAfterLimitNote"; visible: continueAfterLimit.visible; textFormat: Text.PlainText; Layout.maximumWidth: workspaces.noteWidth; wrapMode: Text.Wrap; opacity: 0.8; text: "Types \"Continue where you stopped.\" into the agents that a limit stopped. Claude Code is left to continue on its own first. A terminal you typed in since the agent's last message gets nothing." }
        QQC2.CheckBox { id: suggestByLimits; objectName: "suggestByLimitsBox"; visible: app.limits.supported; text: "Suggest the tool with more left for new agents" }
        QQC2.TextField { id: scratch; objectName: "scratchFolders"; Kirigami.FormData.label: "Scratch folders:"; Layout.fillWidth: true; font.family: "monospace" }
        QQC2.TextField { id: graduate; Kirigami.FormData.label: "Graduated repos go to:"; Layout.fillWidth: true; font.family: "monospace" }
                }
            }
            InsightSettings {
                id: insight
                Layout.fillWidth: true
            }
            Panel {
                title: "Programs"
                Layout.fillWidth: true
                Kirigami.FormLayout {
                    Layout.fillWidth: true
        ProgramRow { id: claudeProgram; agent: "claude"; Kirigami.FormData.label: "Claude Code:"; Layout.fillWidth: true }
        ProgramRow { id: codexProgram; agent: "codex"; Kirigami.FormData.label: "Codex:"; Layout.fillWidth: true }
        QQC2.Label { objectName: "programsThisComputer"; visible: text !== ""; text: app.thisComputerNote; opacity: 0.7; font: Kirigami.Theme.smallFont; Layout.fillWidth: true; wrapMode: Text.Wrap }
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            Layout.alignment: Qt.AlignTop
            spacing: Kirigami.Units.largeSpacing
            Panel {
                title: "Search old work"
                visible: app.search.supported
                Layout.fillWidth: true
                RowLayout {
                    Layout.fillWidth: true
                    QQC2.Label { textFormat: Text.PlainText; Layout.fillWidth: true; wrapMode: Text.Wrap; text: app.search.indexLine || "The index of old conversations" }
                    QQC2.Button { objectName: "settingsDeleteIndex"; text: "Delete the index\u2026"; onClicked: deleteIndex.open() }
                }
                SearchIndexDialog { id: deleteIndex }
            }
            Panel {
                title: "Updates"
                visible: app.updateSupported
                Layout.fillWidth: true
                Kirigami.FormLayout {
                    Layout.fillWidth: true
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "versionLabel"
            visible: app.updateSupported
            Kirigami.FormData.label: "Version:"
            text: app.appVersion + (app.updateInfo.currentVersion !== "" && app.updateInfo.currentVersion !== app.appVersion ? " (Core " + app.updateInfo.currentVersion + ")" : "")
        }
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "lastCheckedLabel"
            visible: app.updateSupported
            Kirigami.FormData.label: "Last checked:"
            text: app.updateInfo.lastChecked !== "" ? app.updateInfo.lastChecked : "never"
        }
        QQC2.CheckBox {
            id: checkUpdates
            objectName: "checkUpdatesBox"
            visible: app.updateSupported
            Kirigami.FormData.label: "New versions:"
            text: "Look for them automatically"
            Accessible.description: "Saved with the Save button below"
        }
        RowLayout {
            visible: app.updateSupported
            spacing: Kirigami.Units.smallSpacing
            QQC2.Button {
                objectName: "checkNowButton"
                text: app.updateInfo.checking ? "Checking\u2026" : "Check Now"
                enabled: !app.updateInfo.checking && !app.updateInfo.busy
                onClicked: app.checkForUpdates()
            }
            PrimaryButton {
                objectName: "settingsUpdateNowButton"
                visible: app.updateInfo.available && app.updateInfo.blocker === ""
                enabled: app.updateInfo.canInstall
                text: app.updateInfo.error !== "" && !app.updateInfo.busy ? "Try Again" : "Update Now"
                icon.name: "system-software-update"
                onClicked: app.installUpdate()
            }
        }
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "updateStatusLabel"
            visible: app.updateSupported && text !== ""
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
            wrapMode: Text.Wrap
            text: app.updateInfo.phase === "installing" ? "Installing\u2026 Your system asks for your password."
                : app.updateInfo.phase === "downloading" ? "Downloading " + app.updateInfo.version + "\u2026" + (app.updateInfo.progress >= 0 ? " " + app.updateInfo.progress + "%" : "")
                : app.updateInfo.available ? "Switchyard " + app.updateInfo.version + " is available." + (app.updateInfo.blocker !== "" ? " " + app.updateInfo.blocker : "")
                : "Switchyard is up to date."
        }
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "updateErrorLabel"
            visible: app.updateSupported && app.updateInfo.error !== ""
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
            wrapMode: Text.Wrap
            text: app.updateInfo.error
            color: Kirigami.Theme.negativeTextColor
        }
                }
            }
            Panel {
                title: "Core"
                Layout.fillWidth: true
                Kirigami.FormLayout {
                    Layout.fillWidth: true
                    QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Status:"; text: app.connectionState === "connected" ? "Connected" : app.connectionState === "connecting" ? "Connecting" : "Not connected"; color: app.connectionState === "connected" ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.negativeTextColor }
                    QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Version:"; text: app.coreVersion }
                }
            }
            Panel {
                title: "Usage today (all agents)"
                Layout.fillWidth: true
                Kirigami.FormLayout {
                    Layout.fillWidth: true
        QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Tokens in / out:"; text: app.formatTokens(app.usageToday.inputTokens || 0) + " / " + app.formatTokens(app.usageToday.outputTokens || 0) }
        QQC2.Label {
            textFormat: Text.PlainText
            Kirigami.FormData.label: "Estimated cost:"
            readonly property var unpriced: app.usageToday.unpricedModels || []
            text: unpriced.length > 0 ? "cost unknown for " + unpriced.join(", ") : "$" + (app.usageToday.costUsd || 0).toFixed(2)
            wrapMode: Text.Wrap
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
        }
        QQC2.Label { textFormat: Text.PlainText; visible: app.loadErrors.usage !== undefined; Kirigami.FormData.label: "Usage:"; text: "Could not load: " + app.loadErrors.usage; color: Kirigami.Theme.negativeTextColor }
                }
            }
        }
    }
}
