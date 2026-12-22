import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The chosen inbox item in full, with what can be done with it.
ColumnLayout {
    id: detail
    property var item: ({})
    readonly property bool has: item !== null && item.id !== undefined
    signal send(var item)
    signal failed(string message)
    spacing: Kirigami.Units.largeSpacing
    readonly property string sourceName: item.source === "jira" ? "Jira" : item.source === "github" ? "GitHub" : "Slack"
    readonly property string linkLabel: has ? app.linkLabel(item.source, item.url) : ""

    function markSeen() { if (has && !item.seen) app.call("inbox.mark_seen", { id: item.id }, function(ok, r, m) { if (!ok) detail.failed(m) }) }

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        Layout.fillHeight: true
        visible: !detail.has
        icon.name: "mail-folder-inbox"
        text: "Nothing chosen"
        explanation: "Choose an item to read it here."
    }

    ColumnLayout {
        visible: detail.has
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            Chip { text: detail.sourceName; iconName: detail.item.source === "slack" ? "chat-conversation" : detail.item.source === "github" ? "vcs-merge-request" : "view-task" }
            QQC2.Label { textFormat: Text.PlainText; text: detail.item.externalId || ""; font.family: "monospace"; opacity: 0.8 }
            QQC2.Label { textFormat: Text.PlainText; visible: !!detail.item.status; text: detail.item.status || ""; opacity: 0.8 }
            Item { Layout.fillWidth: true }
            QQC2.Label { textFormat: Text.PlainText; text: detail.has ? app.formatTime(detail.item.updatedAt) : ""; opacity: 0.6 }
            QQC2.ToolButton {
                objectName: "inboxDetailLink"
                visible: detail.linkLabel !== ""
                text: app.plainText(detail.linkLabel)
                icon.name: "internet-services"
                onClicked: { detail.markSeen(); app.openWebLink(detail.item.url) }
            }
        }
        Kirigami.Heading {
            Layout.fillWidth: true
            level: 2
            text: detail.item.title || ""
            textFormat: Text.PlainText // from outside: never markup
            wrapMode: Text.Wrap
        }
        Flow {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            PrimaryButton {
                objectName: "inboxSend"
                visible: !detail.item.sessionId
                text: "Send to agent"
                icon.name: "media-playback-start"
                onClicked: { detail.markSeen(); detail.send(detail.item) }
            }
            QQC2.Button { visible: !!detail.item.sessionId; text: "Open agent"; icon.name: "go-next"; onClicked: app.openAgent(detail.item.sessionId, "terminal") }
            QQC2.Label { visible: !!detail.item.sessionId; text: "An agent is already working on this"; opacity: 0.7 }
            QQC2.Button {
                visible: !detail.item.dismissed
                text: "Dismiss"
                icon.name: "dialog-close"
                onClicked: app.call("inbox.dismiss", { id: detail.item.id }, function(ok, r, m) { if (!ok) detail.failed(m) })
            }
            QQC2.Button { visible: !detail.item.seen; text: "Mark seen"; icon.name: "mail-mark-read"; onClicked: detail.markSeen() }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.Label {
            textFormat: Text.PlainText
            visible: !!detail.item.changes && detail.item.changes.length > 0
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.highlightColor
            text: "Changed since you last looked: " + (detail.item.changes || []).join(", ")
        }
        QQC2.ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            QQC2.TextArea {
                readOnly: true
                background: null
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                textFormat: TextEdit.PlainText
                text: detail.item.body || "No more text."
                opacity: detail.item.body ? 1 : 0.6
                Accessible.name: "Text of the item"
            }
        }
    }
}
