import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// What the agent asks, hanging from the orange bar over the terminal. The terminal is a widget above the QML scene,
/// so it is cut back by `covered`; its size never changes. Everything an agent wrote is shown as plain text.
FocusScope {
    id: drop
    objectName: "questionDropdown"
    property real maximumHeight: 0
    readonly property bool shown: app.question.open
    readonly property var card: app.question.card
    readonly property var controls: app.question.controls
    readonly property bool finished: card.kind === "finished"
    readonly property color mark: Brand.askMark(finished)
    readonly property var colors: Brand.ask(Kirigami.Theme.backgroundColor.hslLightness < 0.5, finished)
    readonly property real gap: Kirigami.Units.largeSpacing
    readonly property real covered: shown ? Math.ceil(height) : 0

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
        if (field.text !== text) field.text = text
    }
    /// The end of a message is the question, so it is what shows first.
    function scrollToStart() {
        const atEnd = card.kind === "message" || card.kind === "finished"
        flick.contentY = atEnd ? Math.max(0, flick.contentHeight - flick.height) : 0
    }
    onShownChanged: {
        if (!shown) return
        syncDraft()
        Qt.callLater(() => { drop.scrollToStart(); (entry.visible && field.enabled ? field : drop).forceActiveFocus() })
    }
    onCardChanged: {
        if (shown) forceActiveFocus() // the keyboard stays here while the old fields go
        syncDraft()
        Qt.callLater(drop.scrollToStart)
    }
    Connections { target: app.question; function onChanged() { drop.syncDraft() } }

    Rectangle { anchors.fill: parent; color: drop.colors.fill }
    Rectangle { objectName: "dropEdge"; anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Kirigami.Units.smallSpacing; color: drop.mark }
    Rectangle { id: bottomLine; objectName: "dropBottom"; anchors { left: parent.left; right: parent.right; bottom: parent.bottom } height: 2; color: drop.mark }
    // Clicks and the wheel stop here and never reach the terminal area underneath.
    MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; onPressed: drop.forceActiveFocus(); onWheel: (wheel) => wheel.accepted = true }

    Flickable {
        id: flick
        objectName: "questionScroll"
        anchors { left: parent.left; right: parent.right; top: parent.top; bottom: footer.top; leftMargin: drop.gap; rightMargin: drop.gap; topMargin: drop.gap; bottomMargin: drop.gap }
        contentWidth: width
        contentHeight: body.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        QQC2.ScrollBar.vertical: QQC2.ScrollBar { policy: flick.contentHeight > flick.height + 1 ? QQC2.ScrollBar.AlwaysOn : QQC2.ScrollBar.AlwaysOff }

        ColumnLayout {
            id: body
            width: flick.width - (flick.contentHeight > flick.height + 1 ? Kirigami.Units.gridUnit : 0)
            spacing: drop.gap

            QQC2.Label {
                objectName: "questionAsker"
                visible: !!drop.card.asker
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: "Asked by the " + (drop.card.asker || "") + " subagent"
                color: drop.colors.quiet
                font: Kirigami.Theme.smallFont
            }
            TextEdit {
                objectName: "questionText"
                visible: text !== ""
                Layout.fillWidth: true
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.Wrap
                text: drop.card.text || ""
                color: drop.colors.text
                font: Kirigami.Theme.defaultFont
                selectionColor: Kirigami.Theme.highlightColor
                selectedTextColor: Kirigami.Theme.highlightedTextColor
            }
            Rectangle {
                visible: !!drop.card.detail
                Layout.fillWidth: true
                implicitHeight: detail.implicitHeight + Kirigami.Units.smallSpacing * 2
                radius: Kirigami.Units.cornerRadius
                color: drop.colors.box
                border.color: drop.colors.edge
                TextEdit {
                    id: detail
                    objectName: "questionDetail"
                    anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.smallSpacing }
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                    text: drop.card.detail || ""
                    color: drop.colors.text
                    font.family: "monospace"
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                }
            }

            Repeater {
                model: drop.card.questions || []
                delegate: ColumnLayout {
                    id: one
                    required property var modelData
                    required property int index
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        visible: text !== ""
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        text: [one.modelData.header, one.modelData.multi ? "Pick any number" : ""].filter(t => t !== "").join(" - ")
                        color: drop.colors.accent
                        font.bold: true
                    }
                    QQC2.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        text: one.modelData.question
                        color: drop.colors.text
                        font.bold: true
                    }
                    Repeater {
                        model: one.modelData.options
                        delegate: QQC2.AbstractButton {
                            id: option
                            required property var modelData
                            required property int index
                            readonly property bool chosen: app.question.revision >= 0 && app.question.picked(one.index, modelData.label)
                            objectName: "option_" + one.index + "_" + index
                            Layout.fillWidth: true
                            enabled: !!drop.controls.choicesEnabled
                            activeFocusOnTab: true
                            padding: Kirigami.Units.smallSpacing * 1.5
                            // Not `text`, where "&" would make an Alt shortcut of the agent's words.
                            Accessible.name: modelData.label + (modelData.description ? ". " + modelData.description : "")
                            Accessible.checkable: !drop.controls.sendsOnPick
                            Accessible.checked: chosen
                            property string clicked
                            onPressed: clicked = drop.card.key
                            onClicked: app.question.pickOption(one.index, index, clicked)
                            background: Rectangle {
                                radius: Kirigami.Units.cornerRadius
                                color: option.hovered && option.enabled ? Qt.tint(drop.colors.box, Qt.rgba(0.96, 0.45, 0, 0.14)) : drop.colors.box
                                border.width: option.chosen || option.visualFocus ? 2 : 1
                                border.color: option.visualFocus ? Kirigami.Theme.focusColor : option.chosen ? Brand.signalOrange : drop.colors.edge
                            }
                            contentItem: RowLayout {
                                spacing: Kirigami.Units.largeSpacing
                                // A radio or a check box; an arrow where the click answers at once.
                                Rectangle {
                                    visible: !drop.controls.sendsOnPick
                                    Layout.alignment: Qt.AlignTop
                                    implicitWidth: Kirigami.Units.iconSizes.small
                                    implicitHeight: implicitWidth
                                    radius: one.modelData.multi ? 3 : width / 2
                                    color: option.chosen ? Brand.signalOrange : "transparent"
                                    border.width: 1
                                    border.color: option.chosen ? Brand.signalOrange : drop.colors.quiet
                                    Kirigami.Icon { anchors.fill: parent; anchors.margins: 2; visible: option.chosen; source: "checkmark"; isMask: true; color: Brand.carbon }
                                }
                                Kirigami.Icon {
                                    visible: !!drop.controls.sendsOnPick
                                    Layout.alignment: Qt.AlignTop
                                    source: "arrow-right"
                                    isMask: true
                                    color: drop.colors.accent
                                    implicitWidth: Kirigami.Units.iconSizes.small
                                    implicitHeight: implicitWidth
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 0
                                    opacity: option.enabled ? 1 : 0.7
                                    QQC2.Label {
                                        Layout.fillWidth: true
                                        textFormat: Text.PlainText
                                        wrapMode: Text.Wrap
                                        text: option.modelData.label
                                        color: drop.colors.text
                                        font.bold: true
                                    }
                                    QQC2.Label {
                                        visible: text !== ""
                                        Layout.fillWidth: true
                                        textFormat: Text.PlainText
                                        wrapMode: Text.Wrap
                                        text: option.modelData.description
                                        color: drop.colors.quiet
                                        font: Kirigami.Theme.smallFont
                                    }
                                }
                            }
                        }
                    }
                    QQC2.TextArea {
                        id: own
                        objectName: "own_" + one.index
                        Layout.fillWidth: true
                        enabled: !!drop.controls.choicesEnabled
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        KeyNavigation.priority: KeyNavigation.BeforeItem
                        // Tab goes on to what follows, as from a field of one line.
                        Keys.onTabPressed: own.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                        Keys.onBacktabPressed: own.nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                        placeholderText: "Or type your own answer\u2026"
                        Accessible.name: "Your own answer to: " + app.plainText(one.modelData.question)
                        Component.onCompleted: text = app.question.draftOwn(one.index)
                        onTextChanged: if (drop.shown && text !== app.question.draftOwn(one.index)) app.question.setOwn(one.index, text)
                        Keys.onPressed: (event) => drop.fieldKey(event, own)
                        Connections {
                            target: app.question
                            function onChanged() {
                                const draft = app.question.draftOwn(one.index)
                                if (own.text !== draft) own.text = draft
                            }
                        }
                    }
                }
            }
        }
    }

    ColumnLayout {
        id: footer
        anchors { left: parent.left; right: parent.right; bottom: bottomLine.top; leftMargin: drop.gap; rightMargin: drop.gap; bottomMargin: drop.gap }
        spacing: Kirigami.Units.smallSpacing

        // There is more below the fold.
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: drop.colors.edge; visible: flick.contentHeight > flick.height + 1 }
        QQC2.Label {
            objectName: "questionNote"
            visible: text !== ""
            Layout.fillWidth: true
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: drop.controls.note || ""
            color: drop.controls.noteKind === "failed" || drop.controls.noteKind === "terminalOnly" ? drop.colors.accent : drop.colors.quiet
            font.bold: drop.controls.noteKind === "failed" || drop.controls.noteKind === "terminalOnly"
        }
        Flow {
            Layout.fillWidth: true
            visible: buttons.count > 0
            spacing: Kirigami.Units.smallSpacing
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
                        QQC2.Button {
                            height: Math.max(implicitHeight, Kirigami.Units.gridUnit * 1.9) // as the primary one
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
            spacing: Kirigami.Units.smallSpacing
            QQC2.ScrollView {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(field.implicitHeight, Kirigami.Units.gridUnit * 5)
                QQC2.TextArea {
                    id: field
                    objectName: "answerField"
                    enabled: !!drop.controls.fieldEnabled
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    placeholderText: drop.controls.placeholder || ""
                    Accessible.name: placeholderText
                    onTextChanged: if (drop.shown && text !== app.question.draftText()) app.question.setText(text)
                    Keys.onPressed: (event) => drop.fieldKey(event, field)
                    KeyNavigation.priority: KeyNavigation.BeforeItem
                }
            }
            Loader {
                Layout.alignment: Qt.AlignBottom
                active: entry.visible
                sourceComponent: drop.controls.sendPrimary ? primarySend : plainSend
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            // Choices have their own fields, so Send stands alone; also when a click on an option answers at once.
            Loader {
                active: !!drop.controls.send && !drop.controls.field
                visible: active
                sourceComponent: primarySend
            }
            Item { Layout.fillWidth: true }
            QQC2.ToolButton {
                objectName: "showInTerminal"
                text: "Show in terminal"
                icon.name: "utilities-terminal"
                Kirigami.Theme.textColor: drop.colors.text
                onClicked: app.question.showInTerminal()
            }
        }
    }

    Component {
        id: primarySend
        PrimaryButton {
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
        QQC2.Button {
            objectName: "answerSend"
            text: "Send"
            enabled: !!drop.controls.sendEnabled
            property string clicked
            onPressed: clicked = drop.card.key
            onClicked: app.question.send(clicked)
        }
    }
}
