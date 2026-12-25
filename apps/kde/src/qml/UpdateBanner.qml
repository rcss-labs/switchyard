import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// A quiet banner at the top of the window: a new version is available, is being installed, or Core was updated and
/// this app should restart. It never blocks anything. Every decision is made in AppController; this only shows it.
Item {
    id: banner
    objectName: "updateBanner"
    readonly property var info: app.updateInfo
    readonly property bool updated: app.updatedTo !== "" && !app.updateBannerVisible && app.connectionState === "connected"
    readonly property bool failed: !info.busy && info.error !== ""
    readonly property bool blocked: info.blocker !== ""
    readonly property string progressText: info.progress >= 0 ? " " + info.progress + "%" : ""
    visible: app.updateBannerVisible || updated
    implicitHeight: card.height + Look.m + Look.xs
    height: visible ? implicitHeight : 0
    readonly property string tone: updated ? "good" : failed ? "bad" : blocked ? "attention" : "info"
    readonly property string wording: {
        if (banner.updated) return "Switchyard was updated to " + app.updatedTo
        if (info.phase === "installing") return "Installing\u2026 Your system asks for your password."
        if (info.phase === "downloading") return "Downloading Switchyard " + info.version + "\u2026" + banner.progressText
        if (banner.failed) return info.error
        if (banner.blocked) return "Switchyard " + info.version + " is available. " + info.blocker
        return "Switchyard " + info.version + " is available"
    }

    readonly property list<QtObject> choices: [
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
            enabled: !banner.info.busy
            text: banner.failed ? "Try Again" : "Update Now"
            icon.name: "system-software-update"
            onTriggered: app.installUpdate()
        },
        Kirigami.Action {
            objectName: "whatsNewAction"
            visible: !banner.updated && banner.info.notes !== ""
            enabled: !banner.info.busy
            text: "What's New"
            onTriggered: notes.open()
        },
        Kirigami.Action {
            objectName: "releasePageAction"
            visible: !banner.updated && banner.info.releaseUrl !== ""
            enabled: !banner.info.busy
            text: "Open Release Page"
            icon.name: "internet-services"
            onTriggered: app.openLink(banner.info.releaseUrl)
        },
        Kirigami.Action {
            objectName: "laterAction"
            visible: !banner.updated
            enabled: !banner.info.busy
            text: "Later"
            onTriggered: app.dismissUpdate()
        }
    ]

    Rectangle { anchors.fill: parent; color: Look.page }
    Rectangle {
        id: card
        objectName: "updateMessage"
        readonly property string text: banner.wording
        x: Look.m
        y: Look.m
        width: parent.width - Look.m * 2
        height: content.implicitHeight + Look.m * 2
        radius: Look.cardRadius
        color: Look.toneWash(banner.tone)
        border.width: 1
        border.color: Qt.alpha(Look.toneDot(banner.tone), 0.5)
        Accessible.role: Accessible.AlertMessage
        Accessible.name: text
        ColumnLayout {
            id: content
            anchors { left: parent.left; right: parent.right; top: parent.top; margins: Look.m }
            spacing: Look.s
            GridLayout {
                Layout.fillWidth: true
                // The buttons go under the words when both do not fit in a line.
                columns: words.implicitWidth + buttons.implicitWidth + columnSpacing <= content.width ? 2 : 1
                columnSpacing: Look.l
                rowSpacing: Look.s
                Words {
                    id: words
                    Layout.fillWidth: true
                    Layout.leftMargin: Look.xs
                    wrapMode: Text.Wrap
                    text: banner.wording
                }
                Row {
                    id: buttons
                    Layout.alignment: Qt.AlignRight
                    spacing: Look.s
                    Repeater {
                        model: banner.choices
                        ActionButton {
                            required property var modelData
                            objectName: modelData.objectName.replace("Action", "Button")
                            visible: modelData.visible
                            enabled: modelData.enabled
                            kind: modelData.objectName === "laterAction" ? "ghost"
                                : modelData.objectName === "updateNowAction" || modelData.objectName === "restartAction" ? "primary" : "normal"
                            text: modelData.text
                            icon.name: modelData.icon.name
                            onClicked: modelData.trigger()
                        }
                    }
                }
            }
            Rectangle {
                objectName: "updateProgress"
                Layout.fillWidth: true
                Layout.preferredHeight: Look.xs
                visible: banner.info.phase === "downloading"
                radius: 2
                color: Qt.alpha(Look.ink, 0.12)
                Accessible.role: Accessible.ProgressBar
                Accessible.name: "Download progress"
                Accessible.description: banner.info.progress >= 0 ? banner.info.progress + " percent" : "starting"
                Rectangle {
                    height: parent.height
                    radius: 2
                    width: parent.width * Math.max(0, banner.info.progress) / 100
                    color: Brand.signalOrange
                }
            }
        }
    }

    SyDialog {
        id: notes
        objectName: "whatsNewDialog"
        title: "What's new in " + info.version
        ColumnLayout {
            spacing: Look.m
            QQC2.ScrollView {
                Layout.fillWidth: true
                Layout.preferredHeight: Look.size(288)
                MarkdownView { objectName: "whatsNewText"; markdown: info.notes }
            }
            RowLayout {
                Layout.fillWidth: true
                Item { Layout.fillWidth: true }
                ActionButton { text: "Close"; onClicked: notes.close() }
            }
        }
    }
}
