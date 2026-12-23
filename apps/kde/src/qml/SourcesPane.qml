import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "Sources"
    function load() {
        const enabled = app.settings.enabled_sources || []
        jira.checked = enabled.indexOf("jira") >= 0
        github.checked = enabled.indexOf("github") >= 0
        slack.checked = enabled.indexOf("slack") >= 0
        jiraUrl.text = app.settings.jira_base_url || ""
        jiraEmail.text = app.settings.jira_email || ""
        jql.text = app.settings.jira_jql || ""
        emoji.text = app.settings.slack_trigger_emoji || ""
        mentions.checked = app.settings.slack_mentions !== false
        mentionDays.value = app.settings.slack_mention_days ?? 7
        savedItems.checked = app.settings.slack_saved !== false
        reactions.checked = app.settings.slack_reactions !== false
    }
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }
    onSaveRequested: {
        const enabled = []
        if (jira.checked) enabled.push("jira")
        if (github.checked) enabled.push("github")
        if (slack.checked) enabled.push("slack")
        saveSettings({ enabled_sources: enabled, jira_base_url: jiraUrl.text, jira_email: jiraEmail.text, jira_jql: jql.text, slack_trigger_emoji: emoji.text,
                       slack_mentions: mentions.checked, slack_mention_days: mentionDays.value, slack_saved: savedItems.checked, slack_reactions: reactions.checked })
    }

    Kirigami.FormLayout {
        Layout.fillWidth: true
        QQC2.CheckBox { id: jira; Kirigami.FormData.label: "Enabled:"; text: "Jira, issues assigned to me" }
        QQC2.CheckBox { id: github; text: "GitHub, review requests and my PRs" }
        QQC2.CheckBox { id: slack; text: "Slack, mentions, saved items and the trigger emoji" }
        QQC2.TextField { id: jiraUrl; Kirigami.FormData.label: "Jira URL:"; Layout.fillWidth: true; placeholderText: "https://example.atlassian.net" }
        QQC2.TextField { id: jiraEmail; Kirigami.FormData.label: "Jira email:"; Layout.fillWidth: true }
        QQC2.TextField { id: jql; Kirigami.FormData.label: "Jira JQL:"; Layout.fillWidth: true; font.family: "monospace" }
        QQC2.TextField { id: emoji; Kirigami.FormData.label: "Slack trigger emoji:"; Layout.fillWidth: true; placeholderText: "robot_face" }
        QQC2.CheckBox { id: mentions; objectName: "slackMentions"; Kirigami.FormData.label: "Slack:"; text: "Mentions" }
        QQC2.CheckBox { id: savedItems; objectName: "slackSaved"; text: "Saved items" }
        QQC2.CheckBox { id: reactions; objectName: "slackReactions"; text: "Reactions" }
        RowLayout {
            Kirigami.FormData.label: "Mentions from the last:"
            Kirigami.FormData.buddyFor: mentionDays
            QQC2.SpinBox { id: mentionDays; objectName: "slackMentionDays"; from: 0; to: 365; editable: true; enabled: mentions.checked; Accessible.name: "Mentions from the last, days" }
            QQC2.Label { text: "days" }
        }
        QQC2.Label { text: "0 means no limit."; opacity: 0.75; font: Kirigami.Theme.smallFont }
    }

    Kirigami.Heading { level: 4; text: "Connector tokens" }
    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        opacity: 0.75
        text: "Tokens are stored by Switchyard Core in your keyring. They are write-only here: once saved they are never shown again."
    }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: !app.connectorsSupported
        type: Kirigami.MessageType.Warning
        text: "This version of Switchyard Core cannot store connector tokens. Update Core to set them here."
    }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.connectors !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load connectors: " + app.loadErrors.connectors)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshConnectors() }
    }
    ColumnLayout {
        Layout.fillWidth: true
        enabled: app.connectorsSupported
        ConnectorTokenRow { connector: "jira"; label: "Jira API token" }
        ConnectorTokenRow { connector: "github"; label: "GitHub token" }
        ConnectorTokenRow { connector: "slack"; label: "Slack user token" }
    }
}
