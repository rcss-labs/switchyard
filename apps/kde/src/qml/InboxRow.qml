import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One inbox item in the list: what it is, where it stands, and its link. Choosing it shows it in full beside the list.
QQC2.ItemDelegate {
    id: row
    required property string itemId
    required property string source
    required property string externalId
    required property string url
    required property string title
    required property string body
    required property string status
    required property bool seen
    required property bool dismissed
    required property string sessionId
    required property var updatedAt
    signal openLink()
    readonly property string sourceName: source === "jira" ? "Jira" : source === "github" ? "GitHub" : "Slack"
    readonly property string linkLabel: app.linkLabel(source, url)
    font: Kirigami.Theme.defaultFont
    opacity: dismissed ? 0.55 : 1
    Accessible.name: title + ", " + sourceName + (seen ? "" : ", new")

    contentItem: RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Rectangle {
            Layout.alignment: Qt.AlignTop
            Layout.topMargin: Kirigami.Units.smallSpacing
            implicitWidth: Kirigami.Units.smallSpacing * 1.6; implicitHeight: implicitWidth; radius: width / 2
            color: row.seen ? "transparent" : Brand.signalOrange
        }
        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            // Painted through a dialog that is taller than the window (the scrolling "New agent" sheet at 960x640),
            // as a stray icon beside its labels; nothing needs it while a dialog covers the list.
            visible: Brand.overlayCount === 0
            source: row.source === "slack" ? "chat-conversation" : row.source === "github" ? "vcs-merge-request" : "view-task"
            implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2
            QQC2.Label { Layout.fillWidth: true; text: row.title; textFormat: Text.PlainText; elide: Text.ElideRight; font.bold: !row.seen }
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label { textFormat: Text.PlainText; text: row.externalId; font.family: "monospace"; font.pointSize: Kirigami.Theme.smallFont.pointSize; opacity: 0.8 }
                QQC2.Label { textFormat: Text.PlainText; visible: row.status !== ""; text: row.status; font: Kirigami.Theme.smallFont; opacity: 0.8; elide: Text.ElideRight; Layout.fillWidth: true }
                Item { visible: row.status === ""; Layout.fillWidth: true }
                QQC2.Label { textFormat: Text.PlainText; text: app.formatTime(row.updatedAt); font: Kirigami.Theme.smallFont; opacity: 0.7 }
            }
            QQC2.Label {
                visible: row.body !== ""
                Layout.fillWidth: true
                text: row.body
                textFormat: Text.PlainText
                maximumLineCount: 2
                wrapMode: Text.Wrap
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                opacity: 0.8
            }
        }
        // Every row has its link: the icon opens it, named by where it goes. Without a link the row says so.
        QQC2.ToolButton {
            objectName: "inboxOpenLink"
            Layout.alignment: Qt.AlignTop
            visible: row.linkLabel !== ""
            text: app.plainText(row.linkLabel)
            display: QQC2.AbstractButton.IconOnly
            icon.name: "internet-services"
            QQC2.ToolTip.text: app.plainText(row.linkLabel)
            QQC2.ToolTip.visible: hovered
            onClicked: row.openLink()
        }
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "inboxNoLink"
            Layout.alignment: Qt.AlignTop
            Layout.maximumWidth: Kirigami.Units.gridUnit * 7
            visible: row.linkLabel === ""
            text: "No link from " + row.sourceName
            font: Kirigami.Theme.smallFont
            elide: Text.ElideRight
            opacity: 0.6
        }
    }
}
