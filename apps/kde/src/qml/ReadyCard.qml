import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Ready for an agent?" (app.ticketCheck). It informs and can ask the reporter; it disables no way to start an agent.
Rectangle {
    id: box
    required property var item
    signal startAnyway()
    readonly property var card: app.ticketCheck.card.item === item.id ? app.ticketCheck.card : ({})
    readonly property var missing: card.missing || []
    readonly property int step: Kirigami.Units.smallSpacing
    property bool filling: false
    function fill() {
        const text = card.text || ""
        if (area.text === text) return
        filling = true
        area.text = text
        filling = false
    }
    onCardChanged: fill()

    objectName: "readyCard"
    visible: !!card.state
    height: visible ? column.implicitHeight + step * 5 : 0
    radius: Kirigami.Units.cornerRadius
    color: Qt.alpha(Kirigami.Theme.textColor, 0.045)

    ColumnLayout {
        id: column
        x: box.step * 3
        y: box.step * 2.5
        width: parent.width - box.step * 6
        spacing: box.step * 1.5

        RowLayout {
            Kirigami.Heading { level: 4; text: "Ready for an agent?"; Layout.fillWidth: true; wrapMode: Text.Wrap }
            QQC2.BusyIndicator { visible: box.card.state === "working"; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
            QQC2.Label { objectName: "readyHeadline"; textFormat: Text.PlainText; text: box.card.headline || ""; font.bold: true }
        }
        Repeater {
            // Ticks for what is there, open circles for what is missing.
            model: (box.card.found || []).map(t => ({ text: t, there: true })).concat(box.missing.map(t => ({ text: t, there: false })))
            RowLayout {
                id: line
                required property var modelData
                required property int index
                Layout.fillWidth: true
                spacing: box.step * 2
                Item {
                    Layout.alignment: Qt.AlignTop
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                    Accessible.name: line.modelData.there ? "There" : "Missing"
                    Kirigami.Icon { anchors.fill: parent; visible: line.modelData.there; source: "checkmark"; color: Kirigami.Theme.positiveTextColor; isMask: true }
                    Rectangle {
                        anchors.centerIn: parent
                        visible: !line.modelData.there
                        width: parent.width * 0.6
                        height: width
                        radius: width / 2
                        color: "transparent"
                        border.width: 1.5
                        border.color: Brand.signalOrange
                    }
                }
                QQC2.Label { objectName: "readyLine"; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: line.modelData.text }
            }
        }
        QQC2.Label {
            objectName: "readyProblem"
            visible: text !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: box.card.problem || ""
            opacity: 0.8
        }
        ColumnLayout {
            visible: box.card.state === "ready" && box.missing.length > 0 && !box.card.askedAt
            Layout.fillWidth: true
            spacing: box.step
            QQC2.Label {
                objectName: "readyWhom"
                textFormat: Text.PlainText
                text: box.card.whom ? "Question for " + box.card.whom : "Question for the reporter"
                font.bold: true
                Layout.fillWidth: true
                wrapMode: Text.Wrap
            }
            QQC2.TextArea {
                id: area
                objectName: "readyText"
                Layout.fillWidth: true
                wrapMode: TextEdit.Wrap
                textFormat: TextEdit.PlainText
                // Without a right to write it is only there to be copied.
                readOnly: (box.card.blocked || "") !== "" || !!box.card.sending
                Accessible.name: "Question"
                onTextChanged: if (!box.filling) app.ticketCheck.setText(box.item.id, text)
            }
            QQC2.Label {
                objectName: "readyBlocked"
                visible: text !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: box.card.blocked || ""
                opacity: 0.8
            }
        }
        QQC2.Label { objectName: "readyAsked"; visible: !!box.card.askedAt; textFormat: Text.PlainText; text: "Asked on " + (box.card.askedAt || ""); opacity: 0.8 }
        Kirigami.InlineMessage {
            objectName: "readyError"
            Layout.fillWidth: true
            visible: (box.card.error || "") !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText(box.card.error || "")
        }
        Flow {
            Layout.fillWidth: true
            spacing: box.step * 2
            PrimaryButton {
                objectName: "readyAsk"
                visible: box.card.state === "ready" && box.missing.length > 0 && !box.card.askedAt && !box.card.blocked
                enabled: !!box.card.canAsk && area.text.trim() !== ""
                text: box.card.sending ? "Asking\u2026" : "Ask in the ticket"
                onClicked: app.ticketCheck.ask()
            }
            QQC2.Button {
                objectName: "readyCopy"
                visible: (box.card.blocked || "") !== "" && area.text !== ""
                text: "Copy"
                icon.name: "edit-copy"
                onClicked: { area.selectAll(); area.copy(); area.deselect() }
            }
            QQC2.Button {
                objectName: "readyStart"
                visible: box.missing.length > 0 && !box.item.sessionId
                text: "Start anyway"
                flat: true
                onClicked: box.startAnyway()
            }
            QQC2.Button {
                objectName: "readyAgain"
                visible: box.card.state !== "working"
                text: "Check again"
                icon.name: "view-refresh"
                flat: true
                onClicked: app.ticketCheck.again()
            }
        }
    }
}
