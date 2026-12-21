import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "General"
    admin: true
    function load() {
        poll.value = app.settings.poll_interval_seconds || 120
        agent.currentIndex = Math.max(0, ["claude", "codex"].indexOf(app.settings.default_agent || "claude"))
        const p = policy.find(app.settings.default_policy || "balanced"); policy.currentIndex = p >= 0 ? p : 0
        planSourced.checked = app.settings.plan_first_sourced !== false
        planBlank.checked = app.settings.plan_first_blank === true
        scratch.text = app.settings.scratch_root || ""
        graduate.text = app.settings.graduate_root || ""
    }
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } function onConfigChanged() { pane.load() } }
    onSaveRequested: saveSettings({
        poll_interval_seconds: poll.value, default_agent: agent.currentIndex === 1 ? "codex" : "claude",
        default_policy: policy.currentText, plan_first_sourced: planSourced.checked, plan_first_blank: planBlank.checked,
        scratch_root: scratch.text, graduate_root: graduate.text })

    Kirigami.FormLayout {
        Layout.fillWidth: true
        QQC2.SpinBox { id: poll; Kirigami.FormData.label: "Check sources every (seconds):"; from: 30; to: 3600; stepSize: 30; editable: true }
        QQC2.ComboBox { id: agent; Kirigami.FormData.label: "Default agent:"; model: ["claude", "codex"]; displayText: currentIndex === 1 ? "Codex" : "Claude Code" }
        QQC2.ComboBox { id: policy; Kirigami.FormData.label: "Default policy:"; model: app.policyNames }
        QQC2.CheckBox { id: planSourced; Kirigami.FormData.label: "Plan first:"; text: "For agents started from a ticket, PR or thread" }
        QQC2.CheckBox { id: planBlank; text: "For blank agents with a first prompt" }
        QQC2.TextField { id: scratch; Kirigami.FormData.label: "Scratch folders:"; Layout.fillWidth: true; font.family: "monospace" }
        QQC2.TextField { id: graduate; Kirigami.FormData.label: "Graduated repos go to:"; Layout.fillWidth: true; font.family: "monospace" }
        Kirigami.Separator { Kirigami.FormData.isSection: true; Kirigami.FormData.label: "Usage (all agents)" }
        QQC2.Label { Kirigami.FormData.label: "Tokens in / out:"; text: app.formatTokens(app.usageToday.inputTokens || 0) + " / " + app.formatTokens(app.usageToday.outputTokens || 0) }
        QQC2.Label {
            Kirigami.FormData.label: "Estimated cost:"
            readonly property var unpriced: app.usageToday.unpricedModels || []
            text: unpriced.length > 0 ? "cost unknown for " + unpriced.join(", ") : "$" + (app.usageToday.costUsd || 0).toFixed(2)
            wrapMode: Text.Wrap
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
        }
        QQC2.Label { visible: app.loadErrors.usage !== undefined; Kirigami.FormData.label: "Usage:"; text: "Could not load: " + app.loadErrors.usage; color: Kirigami.Theme.negativeTextColor }
    }
}
