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
    readonly property string sourceName: source === "jira" ? "Jira" : source === "github" ? "GitHub" : "Slack"
    readonly property string linkLabel: app.linkLabel(source, url)
    font: Kirigami.Theme.defaultFont
    opacity: dismissed ? 0.55 : 1
    Accessible.name: title + ", " + sourceName + (seen ? "" : ", new")

    contentItem: RowLayout {
        spacing: Kirigami.Units.smallSpacing
        // The dot of a new item; a check box on hover and while several are picked.
        Item {
            Layout.alignment: Qt.AlignTop
            implicitWidth: check.implicitWidth
            implicitHeight: check.implicitHeight
            Rectangle {
                anchors.centerIn: parent
                visible: !check.visible
                width: Kirigami.Units.smallSpacing * 1.6; height: width; radius: width / 2
                color: row.seen ? "transparent" : Brand.signalOrange
            }
            QQC2.CheckBox {
                id: check
                objectName: "inboxCheck_" + row.itemId
                visible: row.picking || row.hovered || hovered
                checked: row.picked
                padding: 0
                Accessible.name: "Select " + row.title
                onClicked: { row.pickToggled(); checked = Qt.binding(() => row.picked) }
            }
        }
        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            source: row.source === "slack" ? "dialog-messages" : row.source === "github" ? "vcs-merge-request" : "view-task"
            implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth
        }
        ColumnLayout {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            spacing: Kirigami.Units.smallSpacing
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                // Number, type and status; in a narrow list the chip goes to a second line instead of being cut.
                Flow {
                    id: what
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: Kirigami.Units.smallSpacing
                    QQC2.Label {
                        textFormat: Text.PlainText
                        // A Slack message has no number worth reading.
                        text: row.source === "slack" ? "Slack" : row.externalId
                        font.family: row.source === "slack" ? Kirigami.Theme.defaultFont.family : "monospace"
                        font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.88
                        opacity: 0.75
                        elide: Text.ElideMiddle
                        width: Math.min(Math.ceil(implicitWidth), what.width)
                        height: Math.max(implicitHeight, state.implicitHeight)
                        verticalAlignment: Text.AlignVCenter
                    }
                    QQC2.Label {
                        visible: text !== "" && row.source !== "slack"
                        textFormat: Text.PlainText
                        text: row.typeLabel
                        font: Kirigami.Theme.smallFont
                        opacity: 0.6
                        elide: Text.ElideRight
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
                }
                QQC2.Label { Layout.alignment: Qt.AlignTop; textFormat: Text.PlainText; text: app.formatTime(row.updatedAt); font: Kirigami.Theme.smallFont; opacity: 0.65 }
            }
            QQC2.Label { Layout.fillWidth: true; text: row.title; textFormat: Text.PlainText; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; font.weight: row.seen ? Font.Normal : Font.Bold }
            QQC2.Label {
                visible: row.preview !== ""
                Layout.fillWidth: true
                text: row.preview
                textFormat: Text.PlainText
                maximumLineCount: 1
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                opacity: 0.65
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
