import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

SettingsPane {
    id: pane
    title: "General"
    saveName: "generalSave"
    /// What hosts.check says about OpenCode here: its version and providers, which agents.programs does not tell.
    property var openCodeCheck: null
    function checkOpenCode() {
        if (!app.kindsSupported) { openCodeCheck = null; return }
        app.call("hosts.check", { name: "local" }, function(ok, r, m) {
            pane.openCodeCheck = ok ? (r.clis || []).find(c => c.agent === "opencode") || null : null
        })
    }
    function lookAtPrograms() { app.refreshPrograms(); checkOpenCode() }
    function path(value) { return value.trim() }
    draftFrom: (settings) => Object.assign({
        poll_interval_seconds: Math.max(30, Math.min(3600, settings.poll_interval_seconds || 120)),
        default_agent: settings.default_agent || "claude",
        remote_control: settings.remote_control !== false,
        scratch_root: settings.scratch_root || "",
        graduate_root: settings.graduate_root || "",
        check_for_updates: settings.check_for_updates !== false,
        suggest_workspace: settings.suggest_workspace !== false,
        ticket_check: settings.ticket_check !== false,
        teach_suggestions: settings.teach_suggestions !== false,
        notice_circles: settings.notice_circles !== false,
        limit_notices: settings.limit_notices !== false,
        continue_after_limit: settings.continue_after_limit === true,
        suggest_agent_by_limits: settings.suggest_agent_by_limits === true,
        on_limit: settings.on_limit || onLimitChoice.fresh,
        plan_reports: settings.plan_reports !== false,
        teach_open_agents: settings.teach_open_agents !== false,
        claude_path: settings.claude_path || "",
        codex_path: settings.codex_path || "",
        opencode_path: settings.opencode_path || ""
    }, insight.draftFrom(settings))
    // A field that already says so is left alone: writing it again would move the cursor.
    fill: (draft) => {
        if (poll.value !== draft.poll_interval_seconds) poll.value = draft.poll_interval_seconds
        agent.select(draft.default_agent)
        remoteControl.checked = draft.remote_control
        if (scratch.text !== draft.scratch_root) scratch.text = draft.scratch_root
        if (graduate.text !== draft.graduate_root) graduate.text = draft.graduate_root
        checkUpdates.checked = draft.check_for_updates
        suggestWorkspace.checked = draft.suggest_workspace
        ticketCheck.checked = draft.ticket_check
        teachSuggestions.checked = draft.teach_suggestions
        noticeCircles.checked = draft.notice_circles
        limitNotices.checked = draft.limit_notices
        continueAfterLimit.checked = draft.continue_after_limit
        suggestByLimits.checked = draft.suggest_agent_by_limits
        onLimitChoice.value = draft.on_limit
        planReports.checked = draft.plan_reports
        teachOpenAgents.checked = draft.teach_open_agents
        if (claudeProgram.text !== draft.claude_path) claudeProgram.text = draft.claude_path
        if (codexProgram.text !== draft.codex_path) codexProgram.text = draft.codex_path
        if (openCodeProgram.text !== draft.opencode_path) openCodeProgram.text = draft.opencode_path
        insight.fill(draft)
    }
    // Only what differs from the stored values is sent: a Core without a setting is never given it.
    collect: () => Object.assign({
        poll_interval_seconds: poll.value, default_agent: agent.wire,
        remote_control: remoteControl.checked, scratch_root: scratch.text, graduate_root: graduate.text,
        check_for_updates: checkUpdates.checked, suggest_workspace: suggestWorkspace.checked, ticket_check: ticketCheck.checked,
        teach_suggestions: teachSuggestions.checked, notice_circles: noticeCircles.checked, limit_notices: limitNotices.checked,
        continue_after_limit: continueAfterLimit.checked, suggest_agent_by_limits: suggestByLimits.checked,
        plan_reports: planReports.checked, teach_open_agents: teachOpenAgents.checked, claude_path: claudeProgram.text, codex_path: codexProgram.text,
        opencode_path: openCodeProgram.text
    }, insight.collect(), app.engineSwitch.supported ? { on_limit: onLimitChoice.value } : {})
    clean: (patch) => {
        for (const key of ["claude_path", "codex_path", "opencode_path"]) if (patch[key] !== undefined) patch[key] = path(patch[key])
        return patch
    }
    problem: (draft) => draft.account_marks.some(m => !insight.complete(m))
        ? "An account is incomplete. Give it its number, context or login and a name, or remove it." : ""
    // The first lookup can take seconds, so ask when the pane is shown, not at start-up.
    onVisibleChanged: if (visible) { lookAtPrograms(); app.search.loadStatus() }
    Component.onCompleted: { load(); if (visible) lookAtPrograms() }
    Connections { target: app; function onAgentKindsChanged() { if (pane.visible) pane.checkOpenCode() } }
    Connections { target: app; function onSettingsChanged() { pane.load() } }

    Card {
        title: "Appearance"
        // Applied at once and kept by the app, not by Core: there is nothing to save.
        SettingRow {
            label: "Theme"
            hint: "Applies at once"
            Segments {
                objectName: "themeChoice"
                prefix: "theme-"
                options: [{ id: "system", label: "System" }, { id: "light", label: "Light" }, { id: "dark", label: "Dark" }]
                current: app.theme
                onPicked: (id) => app.theme = id
            }
        }
        Words {
            objectName: "themeError"
            visible: app.themeError !== ""
            Layout.fillWidth: true
            Layout.margins: Look.l
            wrapMode: Text.Wrap
            color: Look.toneInk("bad")
            text: app.themeError
        }
    }
    Card {
        objectName: "workspacesPanel"
        title: "New agents"
        SettingRow {
            label: "Default agent"
            KindDropdown { id: agent; objectName: "defaultAgentBox"; Accessible.name: "Default agent" }
        }
        SwitchRow {
            id: suggestWorkspace
            switchName: "suggestWorkspaceBox"
            label: "Suggest the repository an agent needs"
            hintName: "suggestWorkspaceNote"
            hint: "Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex"
        }
        SwitchRow { id: suggestByLimits; switchName: "suggestByLimitsBox"; visible: app.limits.supported; label: "Suggest the tool with more left for new agents" }
        SwitchRow {
            id: remoteControl
            switchName: "remoteControlSetting"
            visible: app.settings.remote_control !== undefined // an older Core does not have the setting
            label: "Remote control for new Claude Code agents"
            hint: "Follow and steer the agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
        }
    }
    Card {
        title: "Inbox and plans"
        SettingRow {
            label: "Check sources every (seconds)"
            QQC2.SpinBox { id: poll; objectName: "settingPoll"; from: 30; to: 3600; stepSize: 30; editable: true; Accessible.name: "Check sources every, in seconds" }
        }
        SwitchRow {
            id: ticketCheck
            switchName: "ticketCheckBox"
            visible: app.ticketCheck.supported
            label: "Check whether a ticket is ready for an agent"
            hintName: "ticketCheckNote"
            hint: "Sends the text of a ticket you open, with its comments, to Claude Code or Codex through your own login."
        }
        SwitchRow {
            id: planReports
            switchName: "planReportsBox"
            visible: app.plan.supported
            label: "Let agents state their plan"
            hintName: "planReportsNote"
            hint: "An agent is told how to state its plan, and the Plan screen shows it."
        }
        SwitchRow {
            id: teachOpenAgents
            switchName: "teachOpenAgentsBox"
            visible: app.settings.teach_open_agents !== undefined // an older Core does not have the setting
            label: "Tell agents how to open other agents"
            hint: "An agent learns the commands yard new and yard list, to open another agent when you ask it to."
        }
        // All of it, as Core sends it: the plan, other agents and Yumdrake, each only when it applies.
        SettingRow {
            visible: app.plan.taughtText !== ""
            label: "What agents are told"
            below: true
            Rectangle {
                Layout.fillWidth: true
                implicitHeight: told.implicitHeight + Look.m * 2
                radius: Look.radius
                color: Look.hover
                border.width: told.activeFocus ? 2 : 0
                border.color: Look.focus
                TextEdit {
                    id: told
                    objectName: "planTaughtText"
                    x: Look.l
                    y: Look.m
                    width: parent.width - Look.l * 2
                    readOnly: true
                    selectByMouse: true
                    selectByKeyboard: true
                    activeFocusOnTab: true
                    textFormat: TextEdit.PlainText // commands with <angle brackets>: never markup
                    wrapMode: TextEdit.Wrap
                    text: app.plan.taughtText
                    color: Look.ink
                    selectionColor: Brand.signalOrange
                    selectedTextColor: Brand.carbon
                    font.pixelSize: Look.size(13)
                    Accessible.name: "What agents are told"
                    // Tab leaves the text, as in any field.
                    Keys.onTabPressed: nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                    Keys.onBacktabPressed: nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                }
            }
        }
        SwitchRow { id: teachSuggestions; switchName: "teachSuggestionsBox"; visible: app.teach.supported; label: "Look each week for what agents should know" }
    }
    Card {
        title: "Notifications and limits"
        visible: app.circles.supported || app.limits.supported || app.engineSwitch.supported
        SwitchRow {
            id: noticeCircles
            switchName: "noticeCirclesBox"
            visible: app.circles.supported
            label: "Notify when an agent seems to go in circles"
            hintName: "noticeCirclesNote"
            hint: "Off: the bar is shown all the same. Nothing ever stops an agent."
        }
        SwitchRow { id: limitNotices; switchName: "limitNoticesBox"; visible: app.limits.supported; label: "Notify about the limits of the plans" }
        // The switch at a limit and its priority, for every agent that follows Settings (docs/api.md "Switching the engine").
        OnLimitChoice {
            id: onLimitChoice
            objectName: "limitsChoice"
            Layout.margins: Look.l
            namePrefix: "settings"
            visible: app.engineSwitch.supported
            priorityTitle: "Default priority"
            onChanged: (next) => onLimitChoice.value = next
        }
        SwitchRow {
            id: continueAfterLimit
            switchName: "continueAfterLimitBox"
            visible: app.limits.supported
            label: "Continue by itself when the limit resets"
            hintName: "continueAfterLimitNote"
            hint: "Types \"Continue where you stopped.\" into the agents that a limit stopped. Claude Code is left to continue on its own first. A terminal you typed in since the agent's last message gets nothing."
        }
    }
    DesktopSearchSection {}
    Card {
        title: "Folders"
        SettingRow {
            label: "Scratch folders"
            below: true
            EntryField { id: scratch; objectName: "scratchFolders"; Layout.fillWidth: true; mono: true; Accessible.name: "Scratch folders" }
            FolderButton { what: "folder for scratch folders"; onChosen: (p) => scratch.text = p }
        }
        SettingRow {
            label: "Graduated repositories go to"
            below: true
            EntryField { id: graduate; objectName: "graduateRoot"; Layout.fillWidth: true; mono: true; Accessible.name: "Graduated repositories go to" }
            FolderButton { what: "folder for graduated repositories"; onChosen: (p) => graduate.text = p }
        }
    }
    InsightSettings { id: insight }
    Card {
        objectName: "programsCard"
        title: "Programs"
        SettingRow { label: "Claude Code"; below: true; ProgramRow { id: claudeProgram; agent: "claude"; Layout.fillWidth: true } }
        SettingRow { label: "Codex"; below: true; ProgramRow { id: codexProgram; agent: "codex"; Layout.fillWidth: true } }
        SettingRow {
            objectName: "opencodeProgramRow"
            visible: app.kindsSupported // an older Core does not know it
            label: app.kindByWire.opencode ? app.kindByWire.opencode.name : "OpenCode"
            below: true
            ProgramRow { id: openCodeProgram; agent: "opencode"; check: pane.openCodeCheck; Layout.fillWidth: true }
        }
        Words {
            objectName: "programsThisComputer"
            visible: text !== ""
            text: app.thisComputerNote
            quiet: true
            small: true
            Layout.fillWidth: true
            Layout.margins: Look.l
            Layout.topMargin: 0
            wrapMode: Text.Wrap
        }
    }
    Card {
        title: "Search old work"
        visible: app.search.supported
        SettingRow {
            label: app.search.indexLine || "The index of old conversations"
            ActionButton { objectName: "settingsDeleteIndex"; text: "Delete the index\u2026"; onClicked: deleteIndex.open() }
        }
        SearchIndexDialog { id: deleteIndex }
    }
    Card {
        title: "Updates"
        visible: app.updateSupported
        SettingRow {
            label: "Version"
            Words {
                objectName: "versionLabel"
                visible: app.updateSupported
                text: app.appVersion + (app.updateInfo.currentVersion !== "" && app.updateInfo.currentVersion !== app.appVersion ? " (Core " + app.updateInfo.currentVersion + ")" : "")
            }
        }
        SettingRow {
            label: "Last checked"
            Words {
                objectName: "lastCheckedLabel"
                visible: app.updateSupported
                text: app.updateInfo.lastChecked !== "" ? app.updateInfo.lastChecked : "never"
            }
        }
        SwitchRow {
            id: checkUpdates
            switchName: "checkUpdatesBox"
            visible: app.updateSupported
            label: "Look for new versions automatically"
            hint: "Saved with Save, at the bottom"
        }
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Look.l
            spacing: Look.s
            Words {
                objectName: "updateStatusLabel"
                visible: app.updateSupported && text !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: app.updateInfo.phase === "installing" ? "Installing\u2026 Your system asks for your password."
                    : app.updateInfo.phase === "downloading" ? "Downloading " + app.updateInfo.version + "\u2026" + (app.updateInfo.progress >= 0 ? " " + app.updateInfo.progress + "%" : "")
                    : app.updateInfo.available ? "Switchyard " + app.updateInfo.version + " is available." + (app.updateInfo.blocker !== "" ? " " + app.updateInfo.blocker : "")
                    : "Switchyard is up to date."
            }
            Words {
                objectName: "updateErrorLabel"
                visible: app.updateSupported && app.updateInfo.error !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: app.updateInfo.error
                color: Look.toneInk("bad")
            }
            RowLayout {
                spacing: Look.s
                ActionButton {
                    objectName: "checkNowButton"
                    text: app.updateInfo.checking ? "Checking\u2026" : "Check Now"
                    enabled: !app.updateInfo.checking && !app.updateInfo.busy
                    onClicked: app.checkForUpdates()
                }
                ActionButton {
                    objectName: "settingsUpdateNowButton"
                    kind: "primary"
                    visible: app.updateInfo.available && app.updateInfo.blocker === ""
                    enabled: app.updateInfo.canInstall
                    text: app.updateInfo.error !== "" && !app.updateInfo.busy ? "Try Again" : "Update Now"
                    icon.name: "system-software-update"
                    onClicked: app.installUpdate()
                }
            }
        }
    }
    Card {
        title: "Core"
        SettingRow {
            label: "Status"
            Pill {
                dotted: true
                tone: app.connectionState === "connected" ? "good" : "bad"
                text: app.connectionState === "connected" ? "Connected" : app.connectionState === "connecting" ? "Connecting" : "Not connected"
            }
        }
        SettingRow { label: "Version"; Words { text: app.coreVersion } }
    }
    Card {
        title: "Usage today (all agents)"
        SettingRow { label: "Tokens in / out"; Words { text: app.formatTokens(app.usageToday.inputTokens || 0) + " / " + app.formatTokens(app.usageToday.outputTokens || 0) } }
        SettingRow {
            readonly property var unpriced: app.usageToday.unpricedModels || []
            label: "Estimated cost"
            hint: unpriced.length > 0 ? "cost unknown for " + unpriced.join(", ") : ""
            Words { visible: text !== ""; text: (app.usageToday.unpricedModels || []).length > 0 ? "" : "$" + (app.usageToday.costUsd || 0).toFixed(2) }
        }
        Words {
            visible: app.loadErrors.usage !== undefined
            text: "Could not load usage: " + app.loadErrors.usage
            color: Look.toneInk("bad")
            Layout.fillWidth: true
            Layout.margins: Look.l
            wrapMode: Text.Wrap
        }
    }
}
