import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Switchyard.Native

/// A terminal without an AI: the owner's shell in a folder. The widget is placed over TerminalSlot by the main window,
/// as for an agent (the same `terminals` bridge).
Item {
    id: page
    objectName: "terminalPage"
    signal renameRequested(string id)
    signal closeRequested(string id)
    readonly property string shellId: app.shells.selected
    readonly property var row: app.shells.rows.find(r => r.id === shellId) || ({})
    readonly property bool gone: row.missing === true
    readonly property bool trouble: terminals.unavailableReason !== "" || terminals.error !== ""
    readonly property color onBlack: "#F3F2EF"

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            title: page.row.name || ""
            sub: app.plainText(page.row.folder || "")
            ActionButton { objectName: "renameTerminalButton"; icon.name: "edit-rename"; tip: "Rename"; onClicked: page.renameRequested(page.shellId) }
            ActionButton { objectName: "closeTerminalButton"; icon.name: "dialog-close"; tip: "Close"; onClicked: page.closeRequested(page.shellId) }
        }
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Rectangle { anchors.fill: parent; color: Brand.carbon }
            TerminalSlot {
                anchors.fill: parent
                anchors.topMargin: endedBar.visible ? endedBar.height : 0
                active: Brand.overlayCount === 0
            }
            // The shell ended by itself (`exit`): the row stays.
            Rectangle {
                id: endedBar
                objectName: "shellEndedBar"
                visible: terminals.exited
                anchors { left: parent.left; right: parent.right; top: parent.top }
                height: Look.size(48)
                color: Qt.tint(Look.page, Look.toneWash("attention"))
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: Look.l
                    anchors.rightMargin: Look.m
                    spacing: Look.s
                    Words { Layout.fillWidth: true; text: "The shell ended." }
                    ActionButton { objectName: "startAgainButton"; text: "Start again"; icon.name: "view-refresh"; onClicked: terminals.restartShell() }
                    ActionButton { objectName: "closeEndedButton"; text: "Close"; icon.name: "dialog-close"; onClicked: page.closeRequested(page.shellId) }
                }
            }
            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - Look.xl * 2, Look.size(560))
                visible: page.gone || (page.trouble && !terminals.ready)
                spacing: Look.l
                Words {
                    objectName: "folderGone"
                    visible: page.gone
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    color: page.onBlack
                    text: "The folder " + app.plainText(page.row.folder || "") + " is gone."
                }
                ActionButton {
                    objectName: "useHomeButton"
                    visible: page.gone
                    Layout.alignment: Qt.AlignHCenter
                    text: "Use the home folder"
                    icon.name: "user-home"
                    onClicked: terminals.useHomeFolder(page.shellId)
                }
                Words {
                    objectName: "shellTrouble"
                    visible: !page.gone && page.trouble
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    color: page.onBlack
                    text: terminals.unavailableReason !== "" ? terminals.unavailableReason : "Could not start the shell: " + terminals.error
                }
                ActionButton {
                    visible: !page.gone && terminals.error !== ""
                    Layout.alignment: Qt.AlignHCenter
                    text: "Try again"
                    icon.name: "view-refresh"
                    onClicked: terminals.retry()
                }
            }
        }
    }
}
