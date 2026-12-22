import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Rectangle {
    id: card
    required property string itemId
    required property string source
    required property string externalId
    required property string url
    required property string title
    required property string body
    required property string status
    required property bool seen
    required property bool dismissed
    required property var changes
    required property string sessionId
    required property var updatedAt
    property bool expanded: false
    signal send(var item)
    signal failed(string message)

    implicitHeight: col.implicitHeight + Kirigami.Units.largeSpacing * 2
    height: implicitHeight
    radius: Kirigami.Units.cornerRadius
    color: Kirigami.Theme.alternateBackgroundColor
    opacity: dismissed ? 0.55 : 1
    border.width: seen ? 0 : 2
    border.color: Brand.signalOrange

    function item() { return { id: itemId, source: source, externalId: externalId, url: url, title: title, body: body, status: status } }
    function markSeen() { if (!seen) app.call("inbox.mark_seen", { id: itemId }, function(ok, r, m) { if (!ok) card.failed(m) }) }

    ColumnLayout {
        id: col
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
        spacing: Kirigami.Units.smallSpacing

        RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Chip { text: card.source === "jira" ? "Jira" : card.source === "github" ? "GitHub" : "Slack"; iconName: card.source === "slack" ? "chat-conversation" : card.source === "github" ? "vcs-merge-request" : "view-task" }
            QQC2.Label { text: card.externalId; font.family: "monospace"; opacity: 0.8 }
            QQC2.Label { text: card.status; opacity: 0.8; Layout.fillWidth: true }
            QQC2.Label { text: app.formatTime(card.updatedAt); opacity: 0.6 }
            Badge { visible: !card.seen; text: "New" }
        }
        QQC2.Label {
            Layout.fillWidth: true
            text: card.title
            textFormat: Text.PlainText // from outside: never markup
            font.bold: !card.seen
            wrapMode: Text.Wrap
            MouseArea { anchors.fill: parent; onClicked: { card.expanded = !card.expanded; card.markSeen() } }
        }
        QQC2.Label {
            visible: card.changes.length > 0
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.highlightColor
            text: "Changed since you last looked: " + card.changes.join(", ")
        }
        QQC2.Label {
            visible: card.body !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            maximumLineCount: card.expanded ? 1000 : 3
            elide: Text.ElideRight
            textFormat: Text.PlainText
            text: card.body
            opacity: 0.85
        }
        RowLayout {
            spacing: Kirigami.Units.smallSpacing
            PrimaryButton {
                visible: card.sessionId === ""
                text: "Send to agent"
                icon.name: "media-playback-start"
                onClicked: { card.markSeen(); card.send(card.item()) }
            }
            QQC2.Button {
                visible: card.sessionId !== ""
                text: "Open agent"
                icon.name: "go-next"
                onClicked: app.openAgent(card.sessionId, "terminal")
            }
            QQC2.Label { visible: card.sessionId !== ""; text: "An agent is already working on this"; opacity: 0.7 }
            QQC2.ToolButton {
                objectName: "inboxOpenLink"
                readonly property string label: app.linkLabel(card.source, card.url)
                visible: label !== ""
                text: label
                icon.name: "internet-services"
                onClicked: { card.markSeen(); app.openWebLink(card.url) }
            }
            QQC2.Label {
                objectName: "inboxNoLink"
                visible: app.linkLabel(card.source, card.url) === ""
                text: "No link from " + (card.source === "jira" ? "Jira" : card.source === "github" ? "GitHub" : "Slack")
                opacity: 0.6
            }
            QQC2.ToolButton { visible: !card.seen; text: "Mark seen"; icon.name: "mail-mark-read"; onClicked: card.markSeen() }
            QQC2.ToolButton {
                visible: !card.dismissed
                text: "Dismiss"
                icon.name: "dialog-close"
                onClicked: app.call("inbox.dismiss", { id: card.itemId }, function(ok, r, m) { if (!ok) card.failed(m) })
            }
            Item { Layout.fillWidth: true }
            QQC2.ToolButton { text: card.expanded ? "Hide details" : "Details"; onClicked: { card.expanded = !card.expanded; card.markSeen() } }
        }
    }
}
