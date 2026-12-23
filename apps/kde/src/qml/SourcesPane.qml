import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings > Sources: a card each for Jira, GitHub and Slack, with whether it works, its switch and its options.
SettingsPane {
    id: pane
    title: "Sources"
    saveName: "sourcesSave"
    /// What the fields were last filled from: what differs from it is the owner's unsaved edit.
    property var loaded: null

    function collect() {
        const on = { jira: jira.checked, github: github.checked, slack: slack.checked }
        const before = (loaded && loaded.enabled_sources) || []
        const enabled = before.filter(s => on[s] !== false)
        for (const s in on) if (on[s] && enabled.indexOf(s) < 0) enabled.push(s)
        return Object.assign({}, loaded, { enabled_sources: enabled, jira_jql: jql.text, slack_trigger_emoji: emoji.text,
            slack_mentions: mentions.checked, slack_mention_days: mentionDays.value, slack_saved: savedItems.checked, slack_reactions: reactions.checked })
    }
    function load() {
        const stored = app.settings
        // A connect or another app changes settings: the owner's unsaved edits stay.
        const shown = loaded && loaded.jira_jql !== undefined ? app.rebasedSettings(collect(), loaded, stored) : stored
        const enabled = shown.enabled_sources || []
        jira.checked = enabled.indexOf("jira") >= 0
        github.checked = enabled.indexOf("github") >= 0
        slack.checked = enabled.indexOf("slack") >= 0
        if (jql.text !== (shown.jira_jql || "")) jql.text = shown.jira_jql || ""
        emoji.text = shown.slack_trigger_emoji || ""
        mentions.checked = shown.slack_mentions !== false
        mentionDays.value = shown.slack_mention_days ?? 7
        savedItems.checked = shown.slack_saved !== false
        reactions.checked = shown.slack_reactions !== false
        loaded = stored
    }
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }
    onSaveRequested: {
        jql.text = app.connectors.jqlOrDefault(jql.text)
        const draft = collect()
        const patch = {}
        for (const key of ["enabled_sources", "jira_jql", "slack_trigger_emoji", "slack_mentions", "slack_mention_days", "slack_saved", "slack_reactions"])
            patch[key] = draft[key]
        saveSettings(patch)
    }

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        opacity: 0.75
        text: "Tokens are never shown again. Core keeps them in your secret store."
    }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.connectors !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load connectors: " + app.loadErrors.connectors)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshConnectors() }
    }

    ConnectorCard {
        service: "jira"
        Layout.maximumWidth: Kirigami.Units.gridUnit * 48
        QQC2.Switch { id: jira; objectName: "sourceSwitch-jira"; text: "Show Jira in the Inbox" }
        QQC2.Label { text: "JQL"; font.bold: true }
        RowLayout {
            Layout.fillWidth: true
            QQC2.TextField {
                id: jql
                objectName: "jiraJql"
                Layout.fillWidth: true
                font.family: "monospace"
                Accessible.name: "JQL"
                onTextChanged: app.connectors.queryEdited()
                onActiveFocusChanged: if (!activeFocus && app.settings.jira_jql !== undefined) text = app.connectors.jqlOrDefault(text)
            }
            QQC2.Button {
                objectName: "jiraTest"
                // An older Core cannot test a query.
                visible: app.connectors.testable
                enabled: !app.connectors.testing
                text: app.connectors.testing ? "Testing..." : "Test"
                Accessible.name: app.connectors.testing ? "Testing the query" : "Test the query"
                onClicked: app.connectors.testQuery(jql.text)
            }
        }
        QQC2.Label {
            objectName: "jqlResult"
            readonly property bool bad: app.connectors.testError !== ""
            readonly property var ink: Brand.status(Kirigami.Theme.backgroundColor.hslLightness < 0.5)
            Layout.fillWidth: true
            visible: bad || app.connectors.testCount !== ""
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: bad ? app.connectors.testError : app.connectors.testCount
            color: bad ? ink.problem : ink.ok
        }
    }
    ConnectorCard {
        service: "github"
        Layout.maximumWidth: Kirigami.Units.gridUnit * 48
        QQC2.Switch { id: github; objectName: "sourceSwitch-github"; text: "Show GitHub in the Inbox" }
    }
    ConnectorCard {
        service: "slack"
        Layout.maximumWidth: Kirigami.Units.gridUnit * 48
        QQC2.Switch { id: slack; objectName: "sourceSwitch-slack"; text: "Show Slack in the Inbox" }
        Kirigami.FormLayout {
            Layout.fillWidth: true
            QQC2.TextField { id: emoji; Kirigami.FormData.label: "Trigger emoji:"; Layout.fillWidth: true; placeholderText: "robot_face" }
            QQC2.CheckBox { id: mentions; objectName: "slackMentions"; Kirigami.FormData.label: "Read:"; text: "Mentions" }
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
    }
}
