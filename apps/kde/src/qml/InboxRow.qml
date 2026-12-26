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
    required property string readableId
    required property string url
    required property string title
    required property string preview
    required property string typeLabel
    required property string chipText
    required property string chipTone
    required property string digestState
    required property bool seen
    required property bool dismissed
    required property string sessionId
    required property var updatedAt
    signal openLink()
    /// Several rows are being picked: each shows its check box.
    property bool picking: false
    property bool picked: false
    signal pickToggled()
    /// Ctrl or Shift with a click.
    signal pickClicked(int modifiers)
    objectName: "inboxRow_" + itemId
    Keys.onSpacePressed: row.pickToggled()
    // Takes only a click with a modifier; any other goes to the row.
    MouseArea {
        anchors.fill: parent
        onPressed: (mouse) => mouse.accepted = (mouse.modifiers & (Qt.ControlModifier | Qt.ShiftModifier)) !== 0
        onClicked: (mouse) => row.pickClicked(mouse.modifiers)
    }
    readonly property string sourceName: source === "jira" ? "Jira" : source === "github" ? "GitHub" : source === "yumdrake" ? "Yumdrake" : source === "aws" ? "AWS" : "Slack"
    readonly property string linkLabel: { app.settings.yumdrake_url; return app.linkLabel(source, url) }
    opacity: dismissed ? 0.55 : 1
    Accessible.name: title + ", " + sourceName + (seen ? "" : ", new")
    hoverEnabled: true
    // The gap between rows is part of the row, so that the list has none of its own.
    topInset: 2; bottomInset: 2
    leftInset: Look.s; rightInset: Look.s
    leftPadding: Look.l; rightPadding: Look.l
    topPadding: Look.s; bottomPadding: Look.s
    background: Rectangle {
        radius: Look.radius + 2
        color: row.highlighted ? Look.pick : row.hovered || row.down ? Look.hover : "transparent"
        border.width: row.visualFocus ? 2 : 0
        border.color: Look.focus
    }

    contentItem: RowLayout {
        spacing: Look.s
        // The dot of a new item; a check box on hover and while several are picked.
        Item {
            Layout.alignment: Qt.AlignTop
            implicitWidth: check.implicitWidth
            implicitHeight: Look.size(18)
            Rectangle {
                anchors.centerIn: parent
                visible: !check.visible
                width: Look.s; height: width; radius: width / 2
                color: row.seen ? "transparent" : Brand.signalOrange
            }
            Tick {
                id: check
                anchors.centerIn: parent
                objectName: "inboxCheck_" + row.itemId
                visible: row.picking || row.hovered || hovered
                checked: row.picked
                padding: 0
                Accessible.name: "Select " + row.title
                onClicked: { row.pickToggled(); checked = Qt.binding(() => row.picked) }
            }
        }
        // The title has the whole width; what says which item it is stands under it.
        ColumnLayout {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            spacing: 2
            Words { objectName: "inboxRowTitle"; Layout.fillWidth: true; text: row.title; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; font.weight: row.seen ? Font.Medium : Font.Bold }
            Words { visible: row.preview !== ""; Layout.fillWidth: true; text: row.preview; quiet: true; small: true }
            RowLayout {
                Layout.fillWidth: true
                spacing: Look.s
                Flow {
                    id: what
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: Look.s
                    Words {
                        // A Slack message has no number worth reading.
                        text: row.source === "slack" ? "Slack" : [row.readableId, row.sourceName, row.typeLabel].filter(t => t !== "").join("  \u00b7  ")
                        small: true; quiet: true
                        wrapMode: Text.Wrap
                        width: Math.min(Math.ceil(implicitWidth), what.width)
                        height: Math.max(implicitHeight, state.implicitHeight)
                        verticalAlignment: Text.AlignVCenter
                    }
                    ToneChip {
                        id: state
                        objectName: "inboxRowChip"
                        visible: text !== ""
                        solid: row.highlighted || row.down
                        width: Math.min(implicitWidth, what.width)
                        text: row.digestState === "working" ? "Summarizing\u2026" : row.digestState === "failed" ? "No summary" : row.chipText
                        tone: row.digestState === "working" ? "info" : row.digestState === "failed" ? "bad" : row.chipTone
                    }
                    Words {
                        objectName: "inboxNoLink"
                        visible: row.linkLabel === ""
                        text: "No link from " + row.sourceName
                        small: true; quiet: true
                        width: Math.min(Math.ceil(implicitWidth), what.width)
                        height: Math.max(implicitHeight, state.implicitHeight)
                        verticalAlignment: Text.AlignVCenter
                    }
                }
                Words { Layout.alignment: Qt.AlignBottom; Layout.bottomMargin: 2; text: app.formatTime(row.updatedAt); small: true; quiet: true }
                // Every row has its link: the icon opens it, named by where it goes. Without a link the row says so.
                ActionButton {
                    objectName: "inboxOpenLink"
                    Layout.alignment: Qt.AlignBottom
                    implicitWidth: Look.size(22)
                    implicitHeight: Look.size(22)
                    visible: row.linkLabel !== ""
                    kind: "ghost"
                    text: app.plainText(row.linkLabel)
                    tip: text
                    contentItem: Item { Glyph { anchors.centerIn: parent; source: "internet-services"; size: 16 } }
                    onClicked: row.openLink()
                }
            }
        }
    }
}
