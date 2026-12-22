import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// A quiet banner at the top of the window: a new version is available, is being installed, or Core was updated and
/// this app should restart. It never blocks anything. Every decision is made in AppController; this only shows it.
ColumnLayout {
    id: banner
    objectName: "updateBanner"
    readonly property var info: app.updateInfo
    readonly property bool updated: app.updatedTo !== "" && !app.updateBannerVisible && app.connectionState === "connected"
    readonly property bool failed: !info.busy && info.error !== ""
    readonly property bool blocked: info.blocker !== ""
    readonly property string progressText: info.progress >= 0 ? " " + info.progress + "%" : ""
    visible: app.updateBannerVisible || updated
    spacing: 0
    height: visible ? implicitHeight : 0

    Kirigami.InlineMessage {
        id: message
        objectName: "updateMessage"
        Layout.fillWidth: true
        visible: true
        showCloseButton: false
        type: banner.updated ? Kirigami.MessageType.Positive
            : banner.failed ? Kirigami.MessageType.Error
            : banner.blocked ? Kirigami.MessageType.Warning : Kirigami.MessageType.Information
        text: app.plainText(wording)
        readonly property string wording: {
            if (banner.updated) return "Switchyard was updated to " + app.updatedTo
            if (info.phase === "installing") return "Installing\u2026 Your system asks for your password."
            if (info.phase === "downloading") return "Downloading Switchyard " + info.version + "\u2026" + banner.progressText
            if (banner.failed) return info.error
            if (banner.blocked) return "Switchyard " + info.version + " is available. " + info.blocker
            return "Switchyard " + info.version + " is available"
        }
        Accessible.role: Accessible.AlertMessage
        Accessible.name: text
        actions: [
            Kirigami.Action {
                objectName: "restartAction"
                visible: banner.updated
                text: "Restart Switchyard"
                icon.name: "view-refresh"
                onTriggered: app.restartSwitchyard()
            },
            Kirigami.Action {
                objectName: "updateNowAction"
                visible: !banner.updated && !banner.blocked
                enabled: !info.busy
                text: banner.failed ? "Try Again" : "Update Now"
                icon.name: "system-software-update"
                onTriggered: app.installUpdate()
            },
            Kirigami.Action {
                objectName: "whatsNewAction"
                visible: !banner.updated && info.notes !== ""
                enabled: !info.busy
                text: "What's New"
                onTriggered: notes.open()
            },
            Kirigami.Action {
                objectName: "releasePageAction"
                visible: !banner.updated && info.releaseUrl !== ""
                enabled: !info.busy
                text: "Open Release Page"
                icon.name: "internet-services"
                onTriggered: app.openLink(info.releaseUrl)
            },
            Kirigami.Action {
                objectName: "laterAction"
                visible: !banner.updated
                enabled: !info.busy
                text: "Later"
                onTriggered: app.dismissUpdate()
            }
        ]
    }
    // A plain bar: the desktop style draws a progress bar too faintly under a message.
    Rectangle {
        objectName: "updateProgress"
        Layout.fillWidth: true
        Layout.preferredHeight: Kirigami.Units.smallSpacing
        visible: info.phase === "downloading"
        color: Kirigami.Theme.alternateBackgroundColor
        Accessible.role: Accessible.ProgressBar
        Accessible.name: "Download progress"
        Accessible.description: info.progress >= 0 ? info.progress + " percent" : "starting"
        Rectangle {
            height: parent.height
            width: parent.width * Math.max(0, info.progress) / 100
            color: Kirigami.Theme.highlightColor
        }
    }

    SyDialog {
        id: notes
        objectName: "whatsNewDialog"
        title: "What's new in " + info.version
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.ScrollView {
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 16
                MarkdownView { objectName: "whatsNewText"; markdown: info.notes }
            }
            RowLayout {
                Layout.fillWidth: true
                Item { Layout.fillWidth: true }
                QQC2.Button { text: "Close"; onClicked: notes.close() }
            }
        }
    }
}
