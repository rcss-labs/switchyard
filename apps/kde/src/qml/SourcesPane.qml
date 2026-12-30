import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings > Sources: a card each for Jira, GitHub, Slack, Yumdrake and AWS, with whether it works, its switch and its options.
SettingsPane {
    id: pane
    title: "Sources"
    heading: "Sources"
    sub: "Where inbox items come from. Tokens are never shown again. Core keeps them in your secret store."
    saveName: "sourcesSave"
    draftFrom: (settings) => {
        const draft = { enabled_sources: (settings.enabled_sources || []).slice(), jira_jql: settings.jira_jql || "",
                        slack_trigger_emoji: settings.slack_trigger_emoji || "" }
        // A Core without the choice of whose failures is sent nothing of it.
        if (settings.yumdrake_everyone !== undefined) draft.yumdrake_everyone = settings.yumdrake_everyone
        // A Core without AWS is sent nothing of it.
        if (app.connectors.aws) draft.aws = app.connectors.awsSetting(settings.aws || {})
        if (app.boards.supported) draft.jira_boards = JSON.parse(JSON.stringify(settings.jira_boards || []))
        return draft
    }
    fill: (draft) => {
        const enabled = draft.enabled_sources || []
        jira.checked = enabled.indexOf("jira") >= 0
        github.checked = enabled.indexOf("github") >= 0
        slack.checked = enabled.indexOf("slack") >= 0
        yumdrake.checked = enabled.indexOf("yumdrake") >= 0
        if (jql.text !== draft.jira_jql) { jql.text = draft.jira_jql; jql.cursorPosition = 0 }
        if (emoji.text !== draft.slack_trigger_emoji) emoji.text = draft.slack_trigger_emoji
        whoseRow.everyone = draft.yumdrake_everyone
        awsCard.fill(draft.aws)
        boards.fill(draft.jira_boards)
    }
    collect: () => {
        const on = { jira: jira.checked, github: github.checked, slack: slack.checked, yumdrake: yumdrake.checked }
        const before = (shownAs && shownAs.enabled_sources) || []
        const enabled = before.filter(s => on[s] !== false)
        for (const s in on) if (on[s] && enabled.indexOf(s) < 0) enabled.push(s)
        const out = { enabled_sources: enabled, jira_jql: jql.text, slack_trigger_emoji: emoji.text }
        if (whoseRow.everyone !== undefined) out.yumdrake_everyone = whoseRow.everyone
        if (app.connectors.aws && (shownAs ? shownAs.aws !== undefined : awsCard.filled)) out.aws = awsCard.draft
        if (app.boards.supported && (shownAs ? shownAs.jira_boards !== undefined : boards.filled)) out.jira_boards = boards.chosen
        return out
    }
    problem: (draft) => draft.aws !== undefined && awsCard.amountBad ? awsCard.amountProblem : ""
    blocked: app.connectors.aws && awsCard.amountBad ? awsCard.amountProblem : ""
    onDiscardRequested: awsCard.reset()
    onSaved: awsCard.saveFailure = ""
    Component.onCompleted: load()
    Connections { target: app; function onSettingsChanged() { pane.load() } }
    // The capability came after the settings were read.
    Connections { target: app.connectors; function onChanged() { if (app.connectors.aws && pane.shownAs && pane.shownAs.aws === undefined) pane.load() } }
    Connections { target: app.boards; function onChanged() { if (app.boards.supported && pane.shownAs && pane.shownAs.jira_boards === undefined) pane.load() } }
    // An empty query is stored as the usual one.
    prepare: () => { jql.text = app.connectors.jqlOrDefault(jql.text) }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.connectors !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load connectors: " + app.loadErrors.connectors)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshConnectors() }
    }

    ConnectorCard {
        service: "jira"
        SwitchRow { id: jira; switchName: "sourceSwitch-jira"; label: "Show Jira in the Inbox" }
        SettingRow {
            label: "JQL"
            below: true
            EntryField {
                id: jql
                objectName: "jiraJql"
                Layout.fillWidth: true
                mono: true
                Accessible.name: "JQL"
                onTextChanged: app.connectors.queryEdited()
                onActiveFocusChanged: if (!activeFocus && app.settings.jira_jql !== undefined) text = app.connectors.jqlOrDefault(text)
            }
            ActionButton {
                objectName: "jiraTest"
                // An older Core cannot test a query.
                visible: app.connectors.testable
                enabled: !app.connectors.testing
                text: app.connectors.testing ? "Testing..." : "Test"
                Accessible.name: app.connectors.testing ? "Testing the query" : "Test the query"
                onClicked: app.connectors.testQuery(jql.text)
            }
        }
        Words {
            objectName: "jqlResult"
            readonly property bool bad: app.connectors.testError !== ""
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.rightMargin: Look.l
            Layout.bottomMargin: Look.m
            visible: bad || app.connectors.testCount !== ""
            wrapMode: Text.Wrap
            text: bad ? app.connectors.testError : app.connectors.testCount
            color: Look.toneInk(bad ? "bad" : "good")
        }
        BoardChoices { id: boards }
    }
    ConnectorCard {
        service: "github"
        SwitchRow { id: github; switchName: "sourceSwitch-github"; label: "Show GitHub in the Inbox" }
    }
    ConnectorCard {
        service: "slack"
        SwitchRow { id: slack; switchName: "sourceSwitch-slack"; label: "Show Slack in the Inbox" }
        SettingRow {
            label: "Trigger emoji"
            EntryField { id: emoji; objectName: "slackTriggerEmoji"; placeholderText: "robot_face"; Accessible.name: "Trigger emoji" }
        }
        Words {
            objectName: "slackTriggerHelp"
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.rightMargin: Look.l
            Layout.bottomMargin: Look.m
            wrapMode: Text.Wrap
            quiet: true
            text: "React to a message with this emoji and it comes into the Inbox, with the conversation around it and a summary. Messages you marked before Slack was connected, or before you changed the emoji, stay out."
        }
    }
    ConnectorCard {
        id: yumdrakeCard
        service: "yumdrake"
        logins: ["yumdrake", "yumdrake_agents"]
        // A Core from before Yumdrake lists neither login.
        visible: info.loaded === true
        readonly property bool cliMissing: (app.connectors.cards["yumdrake_agents"] || {}).cliMissing === true
        SwitchRow { id: yumdrake; switchName: "sourceSwitch-yumdrake"; label: "Failed runs in the Inbox" }
        SettingRow {
            id: whoseRow
            /// The choice as the pane holds it; undefined for a Core without it.
            property var everyone: undefined
            visible: everyone !== undefined
            label: "Whose failures"
            below: true
            Segments {
                prefix: "yumdrakeWhose-"
                enabled: yumdrake.checked
                opacity: enabled ? 1 : 0.5
                Accessible.name: "Whose failures"
                options: [{ id: "mine", label: "Only my failures" }, { id: "all", label: "Failures from all users" }]
                current: whoseRow.everyone ? "all" : "mine"
                onPicked: (id) => whoseRow.everyone = id === "all"
            }
        }
        ColumnLayout {
            visible: yumdrakeCard.cliMissing
            Layout.fillWidth: true
            Layout.margins: Look.l
            spacing: Look.xs
            Words {
                objectName: "yumdrakeCliMissing"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "The yumdrake command isn't installed here, so agents can't use it"
                color: Look.toneInk("attention")
            }
            WebLink {
                objectName: "yumdrakeReleases"
                text: "Yumdrake CLI releases"
                onClicked: app.openWebLink(app.connectors.releases)
            }
        }
        Words {
            objectName: "yumdrakeHelp"
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.rightMargin: Look.l
            Layout.bottomMargin: Look.m
            wrapMode: Text.Wrap
            quiet: true
            text: "Agents can read every log their token allows. Give view_logs only for environments whose logs an AI may read."
        }
    }
    AwsCard { id: awsCard }
    CalendarCard {}
}
