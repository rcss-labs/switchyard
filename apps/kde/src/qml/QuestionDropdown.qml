import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// What the agent asks, hanging from the orange bar over the terminal. The terminal is a widget above the QML scene,
/// so it is cut back by `covered`; its size never changes. Everything an agent wrote is shown as plain text.
FocusScope {
    id: drop
    /// "Show in terminal" was pressed.
    signal terminalAsked()
    objectName: "questionDropdown"
    property real maximumHeight: 0
    readonly property bool shown: app.question.open
    readonly property var card: app.question.card
    readonly property var controls: app.question.controls
    readonly property bool finished: card.kind === "finished"
    readonly property color mark: Brand.askMark(finished)
    readonly property var colors: Brand.ask(Look.dark, finished)
    readonly property real gap: Look.m
    readonly property real side: Look.xl
    readonly property real covered: shown ? Math.ceil(height) : 0

    /// The field for an answer in words.
    property Item field
    Connections { target: drop.field ? drop.field.Keys : null; function onPressed(event) { drop.fieldKey(event, drop.field) } }

    visible: shown
    height: shown ? Math.min(maximumHeight, body.implicitHeight + footer.implicitHeight + gap * 3 + bottomLine.height) : 0
    Keys.onEscapePressed: app.question.close()

    /// A new or a next question: its field takes the keyboard once it takes an answer.
    readonly property bool fieldReady: shown && !!controls.field && !!controls.fieldEnabled
    onFieldReadyChanged: if (fieldReady) Qt.callLater(() => field.forceActiveFocus())

    // A held key sends once: not the question that follows.
    function isReturn(event) { return event.key === Qt.Key_Return || event.key === Qt.Key_Enter }
    function sendKey(event) {
        event.accepted = true
        if (!event.isAutoRepeat) app.question.send(card.key)
    }
    // In a field Return sends, as in the terminal, and Shift+Return is the field's own: a new line. While an input
    // method composes, Return is its own, and from an empty field nothing is sent.
    function fieldKey(event, field) {
        if (!isReturn(event) || field.inputMethodComposing) return
        const modifiers = event.modifiers & ~Qt.KeypadModifier
        if (modifiers === Qt.ControlModifier) sendKey(event)
        else if (modifiers === Qt.NoModifier) {
            if (field.text.trim() !== "") sendKey(event)
            else event.accepted = true
        }
    }
    // Outside the fields only Ctrl+Return sends.
    Keys.onPressed: (event) => { if (isReturn(event) && (event.modifiers & Qt.ControlModifier)) sendKey(event) }

    /// The field shows the draft of the question on screen, also after it was sent or given back.
    function syncDraft() {
        const text = app.question.draftText()
        if (field && field.text !== text) field.text = text
    }
    /// The end of a message is the question, so it is what shows first.
    function scrollToStart() {
        const atEnd = card.kind === "message" || card.kind === "finished"
        flick.contentY = atEnd ? Math.max(0, flick.contentHeight - flick.height) : 0
    }
    onShownChanged: {
        if (!shown) return
        syncDraft()
        Qt.callLater(() => { drop.scrollToStart(); (entry.visible && field && field.enabled ? field : drop).forceActiveFocus() })
    }
    onCardChanged: {
        if (shown) forceActiveFocus() // the keyboard stays here while the old fields go
        syncDraft()
        Qt.callLater(drop.scrollToStart)
    }
    Connections { target: app.question; function onChanged() { drop.syncDraft() } }

    Rectangle { anchors.fill: parent; color: drop.colors.fill }
    Rectangle { objectName: "dropEdge"; anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Look.xs; color: drop.mark }
    Rectangle { id: bottomLine; objectName: "dropBottom"; anchors { left: parent.left; right: parent.right; bottom: parent.bottom } height: 2; color: drop.mark }
    // Clicks and the wheel stop here and never reach the terminal area underneath.
    MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; onPressed: drop.forceActiveFocus(); onWheel: (wheel) => wheel.accepted = true }

    Flickable {
        id: flick
        objectName: "questionScroll"
        anchors { left: parent.left; right: parent.right; top: parent.top; bottom: footer.top; leftMargin: drop.side; rightMargin: drop.side; topMargin: drop.gap; bottomMargin: drop.gap }
        contentWidth: width
        contentHeight: body.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        QQC2.ScrollBar.vertical: QQC2.ScrollBar { policy: flick.contentHeight > flick.height + 1 ? QQC2.ScrollBar.AlwaysOn : QQC2.ScrollBar.AlwaysOff }

        AskBody {
            id: body
            width: flick.width - (flick.contentHeight > flick.height + 1 ? Look.l : 0)
            agentId: app.selectedAgentId
            card: drop.card
            controls: drop.controls
            colors: drop.colors
            live: drop.shown
            onFieldKey: (event, field) => drop.fieldKey(event, field)
        }
    }

    ColumnLayout {
        id: footer
        anchors { left: parent.left; right: parent.right; bottom: bottomLine.top; leftMargin: drop.side; rightMargin: drop.side; bottomMargin: drop.gap }
        spacing: Look.s

        // There is more below the fold.
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: drop.colors.edge; visible: flick.contentHeight > flick.height + 1 }
        Words {
            objectName: "questionNote"
            visible: text !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: drop.controls.note || ""
            color: drop.controls.noteKind === "failed" || drop.controls.noteKind === "terminalOnly" ? drop.colors.accent : drop.colors.quiet
            font.weight: drop.controls.noteKind === "failed" || drop.controls.noteKind === "terminalOnly" ? Font.DemiBold : Font.Normal
        }
        Flow {
            Layout.fillWidth: true
            visible: buttons.count > 0
            spacing: Look.s
            Repeater {
                id: buttons
                model: drop.controls.buttons || []
                delegate: Loader {
                    id: slot
                    required property var modelData
                    required property int index
                    sourceComponent: modelData.primary ? primary : plain
                    Component {
                        id: primary
                        PrimaryButton {
                            implicitHeight: Look.control
                            objectName: "answer_" + slot.index
                            text: slot.modelData.title
                            enabled: slot.modelData.enabled
                            property string clicked
                            onPressed: clicked = drop.card.key
                            onClicked: app.question.clickButton(slot.index, clicked)
                        }
                    }
                    Component {
                        id: plain
                        ActionButton {
                            objectName: "answer_" + slot.index
                            text: slot.modelData.title
                            enabled: slot.modelData.enabled
                            property string clicked
                            onPressed: clicked = drop.card.key
                            onClicked: app.question.clickButton(slot.index, clicked)
                        }
                    }
                }
            }
        }
        RowLayout {
            id: entry
            Layout.fillWidth: true
            visible: !!drop.controls.field
            spacing: Look.s
            EntryArea {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.max(Look.control, Math.min(area.implicitHeight + 4, Look.size(96)))
                area.objectName: "answerField"
                area.enabled: !!drop.controls.fieldEnabled
                area.textFormat: TextEdit.PlainText
                placeholderText: drop.controls.placeholder || ""
                area.Accessible.name: drop.controls.placeholder || ""
                area.onTextChanged: if (drop.shown && area.text !== app.question.draftText()) app.question.setText(area.text)
                Component.onCompleted: drop.field = area
            }
            Loader {
                Layout.alignment: Qt.AlignBottom
                active: entry.visible
                sourceComponent: drop.controls.sendPrimary ? primarySend : plainSend
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.s
            // Choices have their own fields, so Send stands alone; also when a click on an option answers at once.
            Loader {
                active: !!drop.controls.send && !drop.controls.field
                visible: active
                sourceComponent: primarySend
            }
            Item { Layout.fillWidth: true }
            ActionButton {
                kind: "ghost"
                objectName: "showInTerminal"
                text: "Show in terminal"
                icon.name: "utilities-terminal-symbolic"
                onClicked: { drop.terminalAsked(); app.question.showInTerminal() }
            }
        }
    }

    Component {
        id: primarySend
        PrimaryButton {
            implicitHeight: Look.control
            objectName: "answerSend"
            fill: drop.mark
            text: "Send"
            enabled: !!drop.controls.sendEnabled
            property string clicked
            onPressed: clicked = drop.card.key
            onClicked: app.question.send(clicked)
        }
    }
    Component {
        id: plainSend
        ActionButton {
            objectName: "answerSend"
            text: "Send"
            enabled: !!drop.controls.sendEnabled
            property string clicked
            onPressed: clicked = drop.card.key
            onClicked: app.question.send(clicked)
        }
    }
}
