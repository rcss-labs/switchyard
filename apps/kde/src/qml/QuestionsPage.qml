import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T

/// Every open question of every agent in one place (docs/superpowers/specs/2026-12-23-answer-and-find-design.md,
/// section 1): the oldest is open, the others are one line each, finished turns are a closed group below.
FocusScope {
    id: page
    objectName: "questionsPage"
    signal openAgent(string id)

    readonly property var current: app.questions.current
    readonly property var card: app.questions.card
    readonly property var controls: app.questions.controls
    readonly property string key: current.key || ""
    /// What AskBody draws with here: the page's own colours, not the orange of the dropdown over a terminal.
    readonly property var colors: ({ box: Look.card, text: Look.ink, quiet: Look.quiet, edge: Look.edge, accent: Brand.ask(Look.dark, false).accent })
    property bool finishedOpen: false

    /// The keys answer only the question that has been on screen for a moment.
    property bool armed: false
    /// The question went while the owner was typing: the rest of their sentence must not answer the next one.
    property bool keysHeld: false
    property bool ownStep: false

    function own(step) { ownStep = true; step(); ownStep = false }
    function typingHere() {
        const item = page.Window.activeFocusItem
        return !!item && item.hasOwnProperty("placeholderText")
    }
    function settle() { armed = false; armer.restart() }
    onKeyChanged: {
        // Also while the answer is still on its way: the card changes later than the key press.
        if (visible && typingHere() && !ownStep && !answered) keysHeld = true
        answered = false
        if (visible) rest()
        settle()
    }
    property bool answered: false
    /// Runs a key or a button. Answered only when an answer is now on its way: what sends nothing must not let the
    /// rest of the owner's sentence through to the next question. Forgotten when it fails, or after a moment.
    function answering(step) {
        const id = current.agentId || ""
        step()
        if (id === "" || !app.question.busy(id)) return
        answered = true
        forget.restart()
    }
    Timer { id: forget; interval: 5000; onTriggered: page.answered = false }
    // Each time it is opened, the oldest question is on top.
    onVisibleChanged: if (visible) { app.questions.restart(); keysHeld = false; rest(); settle() }
    /// The keyboard on the page itself: forceActiveFocus() on a scope would give it back to the last field.
    function rest() { resting.forceActiveFocus() }
    Item { id: resting; focus: true }
    Timer { id: armer; interval: 400; onTriggered: page.armed = true }
    // The ages of the lines.
    Timer { interval: 30000; repeat: true; running: page.visible; onTriggered: app.questions.refresh() }

    function click(button, clicked) { if (armed) answering(() => app.questions.click(button, clicked)) }
    function send() { if (armed) answering(() => app.question.sendFor(current.agentId, key)) }
    function focusField() {
        const target = fieldRow.visible ? field.area : body.firstField()
        if (target && target.enabled) target.forceActiveFocus()
    }

    Keys.onPressed: (event) => {
        if (event.key === Qt.Key_Escape) { keysHeld = false; rest(); event.accepted = true; return }
        const modifiers = event.modifiers & ~Qt.KeypadModifier
        const isReturn = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        // Outside the fields only Ctrl+Return sends, as in the dropdown.
        if (isReturn && modifiers === Qt.ControlModifier) { event.accepted = true; if (!event.isAutoRepeat) send(); return }
        if (modifiers !== Qt.NoModifier || key === "") return
        const digit = event.key - Qt.Key_0
        const yes = event.key === Qt.Key_Y, no = event.key === Qt.Key_N
        const skip = event.key === Qt.Key_S || event.key === Qt.Key_Down
        const type = event.key === Qt.Key_T || event.key === Qt.Key_Tab
        if (!(yes || no || skip || type || isReturn || (digit >= 1 && digit <= 9))) return
        event.accepted = true
        if (event.isAutoRepeat || !armed || keysHeld) return
        if (yes || no) answering(() => app.questions.press(yes, key))
        else if (skip) own(app.questions.skip)
        else if (type) focusField()
        else if (isReturn) { const next = app.questions.lines.find(line => !line.openOnly); if (next) own(() => app.questions.openLine(next.agentId)) }
        else answering(() => app.questions.pick(digit - 1, key))
    }

    TapHandler { onTapped: { page.keysHeld = false; page.rest() } }
    Rectangle { anchors.fill: parent; color: Look.page }

    component Bar: Rectangle {
        property string name
        visible: name !== ""
        anchors { left: parent.left; top: parent.top; bottom: parent.bottom; margins: 2 }
        width: 3
        radius: 1.5
        color: Brand.projectColor(name)
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        PageHeader {
            objectName: "questionsHeading"
            title: "Questions"
            sub: app.questions.count === 0 ? "Everything your agents are waiting to hear from you"
                : app.questions.count === 1 ? "1 question for you" : app.questions.count + " questions for you"
            Words { text: "Keys are off while this changed"; visible: page.keysHeld; quiet: true }
        }

        PageBody {
            id: flick
            Layout.fillWidth: true
            Layout.fillHeight: true

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Look.m

                Words {
                    objectName: "questionsNotice"
                    visible: text !== ""
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: app.questions.notice
                    color: page.colors.accent
                    font.weight: Font.DemiBold
                    TapHandler { onTapped: app.questions.dismissNotice() }
                }
                EmptyNote {
                    objectName: "noQuestions"
                    visible: app.questions.count === 0
                    Layout.fillWidth: true
                    Layout.topMargin: Look.xl * 2
                    Layout.bottomMargin: Look.xl * 2
                    iconName: "dialog-ok-apply"
                    title: "Nobody asks you anything."
                    text: "When an agent asks something, you can answer it here."
                }

                // The open question.
                Rectangle {
                    id: open
                    objectName: "openQuestion"
                    visible: page.key !== ""
                    Layout.fillWidth: true
                    implicitHeight: openContent.implicitHeight + Look.l * 2
                    radius: Look.cardRadius
                    color: Look.card
                    border.color: Look.line
                    Rectangle { x: 1; y: Look.cardRadius; width: 3; height: parent.height - Look.cardRadius * 2; radius: 2; color: Brand.signalOrange }
                    Bar { name: page.current.color || ""; anchors.leftMargin: Look.s }

                    ColumnLayout {
                        id: openContent
                        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Look.l; leftMargin: Look.xl }
                        spacing: Look.m

                        // Who asks.
                        RowLayout {
                            spacing: Look.m
                            Words {
                                Layout.fillWidth: true
                                text: (page.current.name || "") + (page.current.meta ? "  \u00b7  " + page.current.meta : "")
                                quiet: true
                            }
                            ActionButton {
                                objectName: "openAgent"
                                visible: !app.questions.openOnly
                                kind: "ghost"
                                text: "Open agent"
                                icon.name: "arrow-right"
                                onClicked: page.openAgent(page.current.agentId)
                            }
                        }
                        Words {
                            objectName: "openTitle"
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            text: page.current.title || ""
                            font.pixelSize: Look.size(17)
                            font.weight: Font.DemiBold
                        }
                        AskBody {
                            id: body
                            Layout.fillWidth: true
                            prefix: "page_"
                            numbered: true
                            sideBySide: true
                            heading: page.current.title || ""
                            agentId: page.current.agentId || ""
                            card: page.card
                            controls: page.controls
                            colors: page.colors
                            live: page.visible
                            enabled: !app.questions.openOnly
                            onFieldKey: (event, field) => page.fieldKey(event, field)
                        }
                        Words {
                            objectName: "openNote"
                            visible: text !== ""
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            text: app.questions.openOnly && !page.controls.note ? "Only the agent's own terminal can answer this one." : page.controls.note || ""
                            quiet: true
                        }
                        Flow {
                            Layout.fillWidth: true
                            spacing: Look.s
                            ActionButton {
                                objectName: "openOnly"
                                kind: "primary"
                                visible: app.questions.openOnly
                                text: "Open agent"
                                onClicked: page.openAgent(page.current.agentId)
                            }
                            Repeater {
                                model: app.questions.buttons
                                delegate: ActionButton {
                                    required property var modelData
                                    required property int index
                                    objectName: "page_answer_" + index
                                    kind: modelData.primary ? "primary" : "normal"
                                    text: modelData.title + (modelData.hint ? "   " + modelData.hint : "")
                                    enabled: modelData.enabled
                                    property string clicked
                                    onPressed: clicked = page.key
                                    onClicked: page.click(index, clicked)
                                }
                            }
                            ActionButton {
                                objectName: "page_skip"
                                kind: "ghost"
                                visible: app.questions.lines.some(line => !line.openOnly)
                                text: "Skip   \u2193"
                                onClicked: page.own(app.questions.skip)
                            }
                            ActionButton {
                                objectName: "page_send"
                                kind: "primary"
                                visible: !!page.controls.send && !page.controls.field && !page.controls.sendsOnPick && !app.questions.openOnly
                                text: "Send"
                                enabled: !!page.controls.sendEnabled
                                onClicked: page.send()
                            }
                        }
                        RowLayout {
                            id: fieldRow
                            visible: !!page.controls.field && !app.questions.openOnly
                            spacing: Look.s
                            EntryArea {
                                id: field
                                Layout.fillWidth: true
                                implicitHeight: Math.min(Math.max(Look.control, area.implicitHeight + 4), Look.size(140))
                                enabled: !!page.controls.fieldEnabled
                                placeholderText: page.controls.placeholder || ""
                                area.objectName: "page_field"
                                area.topPadding: 6; area.bottomPadding: 6
                                area.textFormat: TextEdit.PlainText
                                area.Accessible.name: area.placeholderText
                                area.onTextChanged: if (page.visible && page.key !== "" && area.text !== app.question.draftTextFor(page.current.agentId)) app.question.setTextFor(page.current.agentId, area.text)
                                onKeyPressed: (event) => page.fieldKey(event, area)
                            }
                            ActionButton {
                                objectName: "page_send_text"
                                Layout.alignment: Qt.AlignBottom
                                text: "Send"
                                enabled: !!page.controls.sendEnabled
                                onClicked: page.send()
                            }
                        }
                    }
                }

                Repeater {
                    model: app.questions.lines
                    delegate: T.AbstractButton {
                        id: line
                        required property var modelData
                        objectName: "line_" + modelData.agentId
                        Layout.fillWidth: true
                        implicitHeight: lineWords.implicitHeight + Look.m * 2
                        activeFocusOnTab: true
                        hoverEnabled: true
                        leftPadding: Look.xl; rightPadding: Look.l
                        topPadding: Look.m; bottomPadding: Look.m
                        Accessible.name: modelData.title + ", " + modelData.name
                        // Without a question that Switchyard can show, there is only the agent to open.
                        onClicked: modelData.openOnly ? page.openAgent(modelData.agentId) : page.own(() => app.questions.openLine(modelData.agentId))
                        Keys.onReturnPressed: clicked()
                        background: Rectangle {
                            radius: Look.cardRadius
                            color: line.hovered ? Look.hover : Look.card
                            border.width: line.visualFocus ? 2 : 1
                            border.color: line.visualFocus ? Look.focus : Look.line
                            Bar { name: line.modelData.color || ""; anchors.leftMargin: Look.s }
                        }
                        contentItem: RowLayout {
                            id: lineWords
                            spacing: Look.m
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2
                                Words { Layout.fillWidth: true; text: line.modelData.title; font.weight: Font.DemiBold }
                                Words { Layout.fillWidth: true; text: line.modelData.name + (line.modelData.meta ? "  \u00b7  " + line.modelData.meta : ""); quiet: true; small: true }
                            }
                            Words {
                                objectName: "lineOpenAgent"
                                visible: line.modelData.openOnly
                                text: "Open agent"
                                color: page.colors.accent
                                font.weight: Font.DemiBold
                            }
                        }
                    }
                }
                Words {
                    visible: app.questions.count > 0
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: "Y yes, N no, a number picks, T types, \u2193 skips, Return opens the next one."
                    quiet: true
                    small: true
                }

                T.AbstractButton {
                    id: toggle
                    objectName: "finishedToggle"
                    visible: app.questions.finished.length > 0
                    Layout.topMargin: Look.m
                    implicitWidth: heading.implicitWidth + Look.s
                    implicitHeight: Look.control
                    activeFocusOnTab: true
                    text: "Finished, your turn (" + app.questions.finished.length + ")"
                    Accessible.name: text
                    onClicked: page.finishedOpen = !page.finishedOpen
                    background: Rectangle { radius: Look.radius; color: "transparent"; border.width: toggle.visualFocus ? 2 : 0; border.color: Look.focus }
                    contentItem: Item {
                        Row {
                            id: heading
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: Look.s
                            Glyph { source: page.finishedOpen ? "arrow-down" : "arrow-right"; size: 16; color: Brand.tealInk(Look.dark); anchors.verticalCenter: parent.verticalCenter }
                            Words { text: toggle.text; color: Brand.tealInk(Look.dark); font.weight: Font.DemiBold; anchors.verticalCenter: parent.verticalCenter }
                        }
                    }
                }
                Repeater {
                    model: page.finishedOpen ? app.questions.finished : []
                    delegate: FinishedTurn {
                        required property string modelData
                        agentId: modelData
                        Layout.fillWidth: true
                        onOpenAgent: page.openAgent(agentId)
                    }
                }
            }
        }
    }

    // In a field Return sends and Shift+Return makes a new line, as in the dropdown.
    function fieldKey(event, input) {
        if (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter) return
        if (input.inputMethodComposing) return
        const modifiers = event.modifiers & ~Qt.KeypadModifier
        if (modifiers !== Qt.NoModifier && modifiers !== Qt.ControlModifier) return
        event.accepted = true
        if (!event.isAutoRepeat && (modifiers === Qt.ControlModifier || input.text.trim() !== "")) send()
    }

    // The field shows the draft of the open question, also after it was sent or given back.
    function syncDraft() {
        const draft = page.current.agentId ? app.question.draftTextFor(page.current.agentId) : ""
        if (field.text !== draft) field.text = draft
    }
    onCardChanged: syncDraft()
    Connections {
        target: app.question
        function onChanged() { page.syncDraft() }
        function onFailed() { page.answered = false }
        function onTerminalOnly() { page.answered = false }
    }
}
