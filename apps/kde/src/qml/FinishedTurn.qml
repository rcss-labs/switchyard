import QtQuick
import QtQuick.Layouts

/// A turn that ended, on the Questions page: teal, with the field for the next message.
Rectangle {
    id: card
    required property string agentId
    signal openAgent()
    signal typing()
    readonly property var turn: app.questions.revision >= 0 ? app.questions.finishedTurn(agentId) : ({})
    readonly property var controls: turn.controls || ({})
    function send() {
        if (field.text.trim() !== "") app.question.sendFor(agentId, turn.key)
    }

    implicitHeight: content.implicitHeight + Look.l * 2
    radius: Look.cardRadius
    color: Look.card
    border.color: Look.line
    Rectangle { x: 1; y: Look.cardRadius; width: 3; height: parent.height - Look.cardRadius * 2; radius: 2; color: Brand.teal }

    ColumnLayout {
        id: content
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Look.l; leftMargin: Look.xl }
        spacing: Look.s
        RowLayout {
            spacing: Look.m
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2
                Words { Layout.fillWidth: true; text: card.turn.name || ""; font.weight: Font.DemiBold }
                Words { Layout.fillWidth: true; text: card.turn.meta || ""; quiet: true; small: true }
            }
            ActionButton {
                objectName: "finishedOpen_" + card.agentId
                kind: "ghost"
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
            quiet: true
            small: true
        }
    }
}
