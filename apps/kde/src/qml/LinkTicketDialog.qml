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
    onOpened: { error.text = ""; search.text = ""; app.setInboxFilter("", false, false) }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        Kirigami.SearchField { id: search; Layout.fillWidth: true; placeholderText: "Search inbox items"; onTextChanged: app.inbox.searchText = text }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 14
            clip: true
            model: app.inbox
            delegate: QQC2.ItemDelegate {
                required property string itemId
                required property string title
                required property string source
                required property string externalId
                width: ListView.view.width
                enabled: !dialog.busy
                text: app.plainText(externalId + "  " + title)
                onClicked: {
                    dialog.busy = true
                    app.call("sessions.link_source", { id: dialog.agent.id, source_item_id: itemId }, function(ok, r, m) {
                        dialog.busy = false
                        if (ok) dialog.close(); else error.text = m
                    })
                }
            }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: list.count === 0
                text: "No inbox items"
                explanation: "Items from Jira, GitHub and Slack appear here once a source is enabled in Settings."
            }
        }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        RowLayout { Layout.fillWidth: true; Item { Layout.fillWidth: true } QQC2.Button { text: "Cancel"; onClicked: dialog.close() } }
    }
    onClosed: { app.inbox.searchText = ""; app.setInboxFilter("", false, false) }
}
