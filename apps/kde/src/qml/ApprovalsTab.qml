import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Pending and past approval requests for this agent (design 8.3).
Item {
    id: tab
    property var agent: ({})
    property string error: ""

    function decide(id, decision, note, openFolder) {
        app.decideApproval(id, decision, note || "", function(ok, r, m) { tab.error = ok ? "" : m }, openFolder === true)
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        Kirigami.InlineMessage { Layout.fillWidth: true; visible: tab.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(tab.error) }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: app.loadErrors.approvals !== undefined
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load approvals: " + app.loadErrors.approvals)
            actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: app.agentApprovals
            spacing: Kirigami.Units.smallSpacing
            topMargin: Kirigami.Units.smallSpacing
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            delegate: Rectangle {
                id: card
                required property string approvalId
                required property string capabilityLabel
                required property string detail
                required property var requestedAt
                required property string decision
                required property string answeredFrom
                required property string note
                required property bool pending
                required property var also
                required property string warning
                required property var folder
                readonly property bool hasFolder: folder !== undefined && folder !== null && folder.shownPath !== undefined
                width: ListView.view.width - Kirigami.Units.largeSpacing * 2
                x: Kirigami.Units.largeSpacing
                implicitHeight: col.implicitHeight + Kirigami.Units.largeSpacing * 2
                height: implicitHeight
                radius: Kirigami.Units.cornerRadius
                color: pending ? Qt.rgba(Brand.signalOrange.r, Brand.signalOrange.g, Brand.signalOrange.b, 0.16) : Kirigami.Theme.alternateBackgroundColor
                border.width: pending ? 2 : 0
                border.color: Brand.signalOrange
                ColumnLayout {
                    id: col
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
                    spacing: Kirigami.Units.smallSpacing
                    RowLayout {
                        QQC2.Label { textFormat: Text.PlainText; text: card.capabilityLabel; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
                        QQC2.Label {
                            textFormat: Text.PlainText
                            opacity: 0.8
                            text: card.pending ? "Pending, " + app.formatTime(card.requestedAt)
                                : (card.decision === "once" ? "Allowed once" : card.decision === "session" ? (card.hasFolder ? "Allowed for this session" : "Allowed for this agent") : card.decision === "always" ? "Always allowed" : "Denied")
                                  + " from the " + (card.answeredFrom === "terminal" ? "terminal" : "app") + ", " + app.formatTime(card.requestedAt)
                        }
                    }
                    QQC2.Label { textFormat: Text.PlainText; text: card.detail; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
                    // Allowing covers the whole command, so every other gated part is listed too.
                    ColumnLayout {
                        objectName: "alsoParts"
                        visible: card.also.length > 0
                        Layout.fillWidth: true
                        spacing: 0
                        QQC2.Label { text: "Allowing this also covers:"; font.bold: true; Layout.fillWidth: true }
                        Repeater {
                            model: card.also
                            RowLayout {
                                required property var modelData
                                Layout.fillWidth: true
                                QQC2.Label { textFormat: Text.PlainText; text: modelData.capabilityLabel; Layout.preferredWidth: Kirigami.Units.gridUnit * 14; elide: Text.ElideRight }
                                QQC2.Label { textFormat: Text.PlainText; text: modelData.detail; font.family: "monospace"; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                            }
                        }
                    }
                    QQC2.Label {
                        objectName: "approvalCardWarning"
                        visible: card.pending && card.warning !== ""
                        Layout.fillWidth: true
                        text: card.warning
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        font.bold: true
                    }
                    QQC2.Label {
                        objectName: "approvalCardFolder"
                        visible: card.pending && card.hasFolder
                        Layout.fillWidth: true
                        text: card.hasFolder ? card.folder.text : ""
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        font.bold: true
                    }
                    QQC2.Label { textFormat: Text.PlainText; visible: card.note !== ""; text: "Note: " + card.note; opacity: 0.8; Layout.fillWidth: true; wrapMode: Text.Wrap }
                    RowLayout {
                        visible: card.pending && !card.hasFolder
                        QQC2.Button { text: "Allow once"; onClicked: tab.decide(card.approvalId, "once") }
                        QQC2.Button { text: "Allow for this agent"; onClicked: tab.decide(card.approvalId, "session") }
                        QQC2.Button { text: "Always"; onClicked: tab.decide(card.approvalId, "always") }
                        QQC2.Button { text: "Deny..."; onClicked: { deny.approvalId = card.approvalId; deny.open() } }
                    }
                    // A request to write outside the workspace: the folder for the session, only this file, deny.
                    RowLayout {
                        objectName: "folderButtons"
                        visible: card.pending && card.hasFolder
                        QQC2.Button { objectName: "cardAllowFolder"; text: card.hasFolder ? "Allow " + card.folder.buttonName + " for this session" : ""; highlighted: true; onClicked: tab.decide(card.approvalId, "session", "", true) }
                        QQC2.Button { objectName: "cardOnlyThisFile"; visible: card.hasFolder && card.folder.allowsOnce; text: "Only this file"; onClicked: tab.decide(card.approvalId, "once") }
                        QQC2.Button { text: "Deny..."; onClicked: { deny.approvalId = card.approvalId; deny.open() } }
                    }
                }
            }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: list.count === 0
                icon.name: "security-high"
                text: "No approval requests"
                explanation: "When this agent hits an action its policy gates, the request appears here and in a banner above."
            }
        }
    }
    DenyDialog { id: deny; property string approvalId; onDenied: (note) => tab.decide(approvalId, "deny", note) }
}
