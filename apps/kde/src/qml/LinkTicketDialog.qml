import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Attach an inbox item to a manual agent so comment-back becomes possible.
SyDialog {
    id: dialog
    property var agent: ({})
    property bool busy: false
    title: "Link to ticket"
    /// What the Inbox showed: the list here is the same model, so it is put back afterwards.
    property var before: null
    onAboutToShow: {
        const f = app.inboxFilter // copied: the property itself follows what is set below
        before = { source: f.source || "", unseen: f.unseenOnly === true, dismissed: f.showDismissed === true, search: app.inbox.searchText }
        buttons.error = ""; search.text = ""
        app.inbox.searchText = ""
        app.setInboxFilter("", false, false)
    }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        EntryField { id: search; Layout.fillWidth: true; iconName: "search"; placeholderText: "Search inbox items"; Accessible.name: placeholderText; onTextChanged: if (dialog.visible) app.inbox.searchText = text }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.preferredHeight: Look.size(240)
            clip: true
            model: app.inbox
            delegate: QQC2.ItemDelegate {
                required property string itemId
                required property string title
                required property string source
                required property string readableId
                width: ListView.view.width
                enabled: !dialog.busy
                text: app.plainText(readableId + "  " + title)
                onClicked: {
                    dialog.busy = true
                    app.call("sessions.link_source", { id: dialog.agent.id, source_item_id: itemId }, function(ok, r, m) {
                        dialog.busy = false
                        if (ok) dialog.close(); else buttons.error = app.plainText(m)
                    })
                }
            }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: list.count === 0
                text: "No inbox items"
                explanation: (app.connectors.aws ? "Items from Jira, GitHub, Slack, Yumdrake and AWS" : app.connectors.yumdrake ? "Items from Jira, GitHub, Slack and Yumdrake" : "Items from Jira, GitHub and Slack") + " appear here once a source is enabled in Settings."
            }
        }
    }
    footer: DialogButtons { id: buttons; objectName: "linkButtons"; acceptText: ""; onRejected: dialog.close() }
    onClosed: {
        if (!before) return
        app.inbox.searchText = before.search
        app.setInboxFilter(before.source, before.unseen, before.dismissed)
        before = null
    }
}
