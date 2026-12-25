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
    property bool filling: false
    function fill() {
        const text = card.text || ""
        if (entry.text === text) return
        filling = true
        entry.text = text
        filling = false
    }
    onCardChanged: fill()

    objectName: "readyCard"
    visible: !!card.state
    height: visible ? column.implicitHeight + Look.l * 2 : 0
    radius: Look.cardRadius
    color: card.state === "ready" && missing.length === 0 ? Look.toneWash("good") : missing.length > 0 ? Look.toneWash("attention") : Look.hover

    ColumnLayout {
        id: column
        x: Look.l
        y: Look.l
        width: parent.width - Look.l * 2
        spacing: Look.s

        RowLayout {
            spacing: Look.s
            Words { text: "Ready for an agent?"; font.weight: Font.DemiBold; Layout.fillWidth: true; wrapMode: Text.Wrap }
            QQC2.BusyIndicator { visible: box.card.state === "working"; running: visible; implicitWidth: Look.size(22); implicitHeight: implicitWidth }
            Words { objectName: "readyHeadline"; text: box.card.headline || ""; font.weight: Font.DemiBold }
        }
        Repeater {
            // Ticks for what is there, open circles for what is missing.
            model: (box.card.found || []).map(t => ({ text: t, there: true })).concat(box.missing.map(t => ({ text: t, there: false })))
            RowLayout {
                id: line
                required property var modelData
                required property int index
                Layout.fillWidth: true
                spacing: Look.s
                Item {
                    Layout.alignment: Qt.AlignTop
                    implicitWidth: Look.size(16)
                    implicitHeight: Look.size(16)
                    Accessible.name: line.modelData.there ? "There" : "Missing"
                    Glyph { anchors.fill: parent; visible: line.modelData.there; source: "checkmark"; color: Look.toneInk("good") }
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
                Words { objectName: "readyLine"; Layout.fillWidth: true; wrapMode: Text.Wrap; text: line.modelData.text }
            }
        }
        Words {
            objectName: "readyProblem"
            visible: text !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: box.card.problem || ""
            quiet: true
        }
        ColumnLayout {
            visible: box.card.state === "ready" && box.missing.length > 0 && !box.card.askedAt
            Layout.fillWidth: true
            spacing: Look.xs
            Words {
                objectName: "readyWhom"
                text: box.card.whom ? "Question for " + box.card.whom : "Question for the reporter"
                font.weight: Font.DemiBold
                Layout.fillWidth: true
                wrapMode: Text.Wrap
            }
            EntryArea {
                id: entry
                Layout.fillWidth: true
                area.objectName: "readyText"
                // Without a right to write it is only there to be copied.
                area.readOnly: (box.card.blocked || "") !== "" || !!box.card.sending
                area.textFormat: TextEdit.PlainText
                area.Accessible.name: "Question"
                area.onTextChanged: if (!box.filling) app.ticketCheck.setText(box.item.id, area.text)
            }
            Words {
                objectName: "readyBlocked"
                visible: text !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: box.card.blocked || ""
                quiet: true
            }
        }
        Words { objectName: "readyAsked"; visible: !!box.card.askedAt; text: "Asked on " + (box.card.askedAt || ""); quiet: true }
        Kirigami.InlineMessage {
            objectName: "readyError"
            Layout.fillWidth: true
            visible: (box.card.error || "") !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText(box.card.error || "")
        }
        Flow {
            Layout.fillWidth: true
            spacing: Look.s
            ActionButton {
                objectName: "readyAsk"
                visible: box.card.state === "ready" && box.missing.length > 0 && !box.card.askedAt && !box.card.blocked
                enabled: !!box.card.canAsk && entry.text.trim() !== ""
                text: box.card.sending ? "Asking\u2026" : "Ask in the ticket"
                onClicked: app.ticketCheck.ask()
            }
            ActionButton {
                objectName: "readyCopy"
                visible: (box.card.blocked || "") !== "" && entry.text !== ""
                text: "Copy"
                icon.name: "edit-copy"
                onClicked: { entry.area.selectAll(); entry.area.copy(); entry.area.deselect() }
            }
            ActionButton {
                objectName: "readyStart"
                visible: box.missing.length > 0 && !box.item.sessionId
                text: "Start anyway"
                kind: "ghost"
                onClicked: box.startAnyway()
            }
            ActionButton {
                objectName: "readyAgain"
                visible: box.card.state !== "working"
                text: "Check again"
                icon.name: "view-refresh"
                kind: "ghost"
                onClicked: app.ticketCheck.again()
            }
        }
    }
}
