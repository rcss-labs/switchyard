import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// A turn that ended, on the Questions page: teal, with the field for the next message.
Rectangle {
    id: card
    required property string agentId
    signal openAgent()
    signal typing()
    readonly property var turn: app.questions.revision >= 0 ? app.questions.finishedTurn(agentId) : ({})
    readonly property var controls: turn.controls || ({})
    readonly property var colors: Brand.ask(Look.dark, true)
    readonly property real gap: Look.l

    function send() {
        if (field.text.trim() !== "") app.question.sendFor(agentId, turn.key)
    }

    implicitHeight: content.implicitHeight + gap * 2
    radius: Look.cardRadius
    color: colors.fill
    border.color: colors.edge
    Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Look.xs; color: Brand.teal }

    ColumnLayout {
        id: content
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: card.gap; leftMargin: card.gap + Look.xs }
        spacing: Look.s
        RowLayout {
            spacing: card.gap
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Look.xs
                Words { Layout.fillWidth: true; text: card.turn.name || ""; color: card.colors.text; font.weight: Font.DemiBold }
                Words { Layout.fillWidth: true; text: card.turn.meta || ""; color: card.colors.quiet; small: true }
            }
            ActionButton {
                kind: "ghost"
                objectName: "finishedOpen_" + card.agentId
                text: "Open agent"
                icon.name: "arrow-right"
                onClicked: card.openAgent()
            }
        }
        Words {
            visible: text !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            maximumLineCount: 6
            elide: Text.ElideRight
            text: card.turn.text || ""
            color: card.colors.text
        }
        RowLayout {
            visible: !card.turn.openOnly
            spacing: Look.s
            EntryField {
                id: field
                objectName: "finishedField_" + card.agentId
                Layout.fillWidth: true
                enabled: !!card.controls.fieldEnabled
                placeholderText: card.controls.placeholder || ""
                Accessible.name: placeholderText
                onTextEdited: app.question.setTextFor(card.agentId, text)
                onActiveFocusChanged: if (activeFocus) card.typing()
                // A held Return sends once.
                Keys.onReturnPressed: (event) => { if (!event.isAutoRepeat) card.send() }
                Keys.onEnterPressed: (event) => { if (!event.isAutoRepeat) card.send() }
                Binding on text { value: app.question.revision >= 0 ? app.question.draftTextFor(card.agentId) : "" }
            }
            ActionButton { objectName: "finishedSend_" + card.agentId; text: "Send"; enabled: !!card.controls.sendEnabled; onClicked: card.send() }
        }
        Words {
            visible: text !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: card.controls.note || ""
            color: card.colors.quiet
            small: true
        }
    }
}
