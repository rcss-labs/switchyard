import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// A turn that ended, on the Questions page: teal, with the field for the next message.
Rectangle {
    id: card
    required property string agentId
    signal openAgent()
    signal typing()
    readonly property var turn: app.questions.revision >= 0 ? app.questions.finishedTurn(agentId) : ({})
    readonly property var controls: turn.controls || ({})
    readonly property var colors: Brand.ask(Kirigami.Theme.backgroundColor.hslLightness < 0.5, true)
    readonly property real gap: Kirigami.Units.largeSpacing

    function send() {
        if (field.text.trim() !== "") app.question.sendFor(agentId, turn.key)
    }

    implicitHeight: content.implicitHeight + gap * 2
    radius: Kirigami.Units.cornerRadius
    color: colors.fill
    border.color: colors.edge
    Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Kirigami.Units.smallSpacing; color: Brand.teal }

    ColumnLayout {
        id: content
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: card.gap; leftMargin: card.gap + Kirigami.Units.smallSpacing }
        spacing: Kirigami.Units.smallSpacing
        RowLayout {
            spacing: card.gap
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                QQC2.Label { textFormat: Text.PlainText; Layout.fillWidth: true; elide: Text.ElideRight; text: card.turn.name || ""; color: card.colors.text; font.bold: true }
                QQC2.Label { textFormat: Text.PlainText; Layout.fillWidth: true; elide: Text.ElideRight; text: card.turn.meta || ""; color: card.colors.quiet; font: Kirigami.Theme.smallFont }
            }
            QQC2.ToolButton {
                objectName: "finishedOpen_" + card.agentId
                text: "Open agent"
                icon.name: "arrow-right"
                Kirigami.Theme.textColor: card.colors.accent
                onClicked: card.openAgent()
            }
        }
        QQC2.Label {
            visible: text !== ""
            Layout.fillWidth: true
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 6
            elide: Text.ElideRight
            text: card.turn.text || ""
            color: card.colors.text
        }
        RowLayout {
            visible: !card.turn.openOnly
            spacing: Kirigami.Units.smallSpacing
            QQC2.TextField {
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
            QQC2.Button { objectName: "finishedSend_" + card.agentId; text: "Send"; enabled: !!card.controls.sendEnabled; onClicked: card.send() }
        }
        QQC2.Label {
            visible: text !== ""
            Layout.fillWidth: true
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: card.controls.note || ""
            color: card.colors.quiet
            font: Kirigami.Theme.smallFont
        }
    }
}
