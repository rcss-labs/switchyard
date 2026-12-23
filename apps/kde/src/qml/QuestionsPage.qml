import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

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
    readonly property bool dark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
    readonly property var colors: Brand.ask(dark, false)
    readonly property real gap: Kirigami.Units.largeSpacing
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
        const target = field.visible ? field : body.firstField()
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

    component Bar: Rectangle {
        property string name
        visible: name !== ""
        anchors { left: parent.left; top: parent.top; bottom: parent.bottom; margins: 2 }
        width: 3
        radius: 1.5
        color: Brand.projectColor(name)
    }

    Flickable {
        id: flick
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.implicitHeight + page.gap * 4
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        QQC2.ScrollBar.vertical: QQC2.ScrollBar {}

        ColumnLayout {
            id: column
            x: (flick.width - width) / 2
            y: page.gap * 2
            width: Math.min(flick.width - page.gap * 4, Kirigami.Units.gridUnit * 44)
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                visible: app.questions.count > 0
                Layout.bottomMargin: page.gap
                Kirigami.Heading {
                    objectName: "questionsHeading"
                    level: 2
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    text: app.questions.count === 1 ? "1 question for you" : app.questions.count + " questions for you"
                }
                QQC2.Label { text: "Keys are off while this changed"; visible: page.keysHeld; opacity: 0.8 }
            }
            QQC2.Label {
                objectName: "questionsNotice"
                visible: text !== ""
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: app.questions.notice
                color: page.colors.accent
                font.bold: true
                TapHandler { onTapped: app.questions.dismissNotice() }
            }
            Kirigami.PlaceholderMessage {
                objectName: "noQuestions"
                visible: app.questions.count === 0
                Layout.fillWidth: true
                Layout.topMargin: page.gap * 3
                Layout.bottomMargin: page.gap * 3
                icon.name: "dialog-ok"
                text: "Nobody asks you anything."
            }

            // The open question.
            Rectangle {
                id: open
                objectName: "openQuestion"
                visible: page.key !== ""
                Layout.fillWidth: true
                implicitHeight: openContent.implicitHeight + page.gap * 2
                radius: Kirigami.Units.cornerRadius
                color: page.colors.fill
                border.color: page.colors.edge
                Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Kirigami.Units.smallSpacing; color: Brand.signalOrange }
                Bar { name: page.current.color || ""; anchors.leftMargin: Kirigami.Units.smallSpacing + 2 }

                ColumnLayout {
                    id: openContent
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: page.gap; leftMargin: page.gap + Kirigami.Units.largeSpacing }
                    spacing: page.gap

                    RowLayout {
                        spacing: page.gap
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            QQC2.Label {
                                objectName: "openTitle"
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                text: page.current.title || ""
                                color: page.colors.text
                                font.bold: true
                            }
                            QQC2.Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                elide: Text.ElideRight
                                text: (page.current.name || "") + (page.current.meta ? "  \u00b7  " + page.current.meta : "")
                                color: page.colors.quiet
                                font: Kirigami.Theme.smallFont
                            }
                        }
                        QQC2.ToolButton {
                            objectName: "openAgent"
                            Layout.alignment: Qt.AlignTop
                            visible: !app.questions.openOnly
                            text: "Open agent"
                            icon.name: "arrow-right"
                            Kirigami.Theme.textColor: page.colors.accent
                            onClicked: page.openAgent(page.current.agentId)
                        }
                    }
                    AskBody {
                        id: body
                        Layout.fillWidth: true
                        prefix: "page_"
                        numbered: true
                        heading: page.current.title || ""
                        agentId: page.current.agentId || ""
                        card: page.card
                        controls: page.controls
                        colors: page.colors
                        live: page.visible
                        enabled: !app.questions.openOnly
                        onFieldKey: (event, field) => page.fieldKey(event, field)
                    }
                    QQC2.Label {
                        objectName: "openNote"
                        visible: text !== ""
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        text: app.questions.openOnly && !page.controls.note ? "Only the agent's own terminal can answer this one." : page.controls.note || ""
                        color: page.colors.quiet
                    }
                    Flow {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing
                        PrimaryButton {
                            objectName: "openOnly"
                            visible: app.questions.openOnly
                            text: "Open agent"
                            onClicked: page.openAgent(page.current.agentId)
                        }
                        Repeater {
                            model: app.questions.buttons
                            delegate: Loader {
                                id: slot
                                required property var modelData
                                required property int index
                                readonly property string label: modelData.title + (modelData.hint ? "   " + modelData.hint : "")
                                sourceComponent: modelData.primary ? primaryAnswer : plainAnswer
                                Component {
                                    id: primaryAnswer
                                    PrimaryButton {
                                        objectName: "page_answer_" + slot.index
                                        text: slot.label
                                        enabled: slot.modelData.enabled
                                        property string clicked
                                        onPressed: clicked = page.key
                                        onClicked: page.click(slot.index, clicked)
                                    }
                                }
                                Component {
                                    id: plainAnswer
                                    QQC2.Button {
                                        height: Math.max(implicitHeight, Kirigami.Units.gridUnit * 1.9) // as the primary one
                                        objectName: "page_answer_" + slot.index
                                        text: slot.label
                                        enabled: slot.modelData.enabled
                                        property string clicked
                                        onPressed: clicked = page.key
                                        onClicked: page.click(slot.index, clicked)
                                    }
                                }
                            }
                        }
                        QQC2.Button {
                            objectName: "page_skip"
                            height: Math.max(implicitHeight, Kirigami.Units.gridUnit * 1.9)
                            visible: app.questions.lines.some(line => !line.openOnly)
                            text: "Skip   \u2193"
                            onClicked: page.own(app.questions.skip)
                        }
                        QQC2.Button {
                            objectName: "page_send"
                            visible: !!page.controls.send && !page.controls.field && !page.controls.sendsOnPick && !app.questions.openOnly
                            highlighted: true
                            text: "Send"
                            enabled: !!page.controls.sendEnabled
                            onClicked: page.send()
                        }
                    }
                    RowLayout {
                        visible: !!page.controls.field && !app.questions.openOnly
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.TextArea {
                            id: field
                            objectName: "page_field"
                            Layout.fillWidth: true
                            enabled: !!page.controls.fieldEnabled
                            textFormat: TextEdit.PlainText
                            wrapMode: TextEdit.Wrap
                            placeholderText: page.controls.placeholder || ""
                            Accessible.name: placeholderText
                            onTextChanged: if (page.visible && page.key !== "" && text !== app.question.draftTextFor(page.current.agentId)) app.question.setTextFor(page.current.agentId, text)
                            KeyNavigation.priority: KeyNavigation.BeforeItem
                            Keys.onPressed: (event) => page.fieldKey(event, field)
                        }
                        QQC2.Button {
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
                delegate: QQC2.AbstractButton {
                    id: line
                    required property var modelData
                    objectName: "line_" + modelData.agentId
                    Layout.fillWidth: true
                    activeFocusOnTab: true
                    padding: page.gap
                    Accessible.name: modelData.title + ", " + modelData.name
                    // Without a question that Switchyard can show, there is only the agent to open.
                    onClicked: modelData.openOnly ? page.openAgent(modelData.agentId) : page.own(() => app.questions.openLine(modelData.agentId))
                    Keys.onReturnPressed: clicked()
                    background: Rectangle {
                        radius: Kirigami.Units.cornerRadius
                        color: line.hovered ? Qt.tint(Kirigami.Theme.alternateBackgroundColor, Qt.rgba(0.96, 0.45, 0, 0.12)) : Kirigami.Theme.alternateBackgroundColor
                        border.width: line.visualFocus ? 2 : 0
                        border.color: Kirigami.Theme.focusColor
                        Bar { name: line.modelData.color || "" }
                    }
                    contentItem: RowLayout {
                        spacing: page.gap
                        QQC2.Label { textFormat: Text.PlainText; text: line.modelData.title; font.bold: true; elide: Text.ElideRight; Layout.fillWidth: true; Layout.minimumWidth: line.width * 0.3 }
                        QQC2.Label {
                            textFormat: Text.PlainText
                            text: line.modelData.name + (line.modelData.meta ? "  \u00b7  " + line.modelData.meta : "")
                            elide: Text.ElideRight
                            Layout.maximumWidth: line.width * 0.6
                            opacity: 0.7
                            font: Kirigami.Theme.smallFont
                        }
                        QQC2.Label {
                            objectName: "lineOpenAgent"
                            visible: line.modelData.openOnly
                            text: "Open agent"
                            color: page.colors.accent
                            font.bold: true
                        }
                    }
                }
            }
            QQC2.Label {
                visible: app.questions.count > 0
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Y yes, N no, a number picks, T types, \u2193 skips, Return opens the next one."
                opacity: 0.6
                font: Kirigami.Theme.smallFont
            }

            QQC2.AbstractButton {
                id: toggle
                objectName: "finishedToggle"
                visible: app.questions.finished.length > 0
                Layout.topMargin: page.gap
                activeFocusOnTab: true
                padding: Kirigami.Units.smallSpacing
                text: "Finished, your turn (" + app.questions.finished.length + ")"
                Accessible.name: text
                onClicked: page.finishedOpen = !page.finishedOpen
                background: Rectangle { color: "transparent"; border.width: toggle.visualFocus ? 2 : 0; border.color: Kirigami.Theme.focusColor }
                contentItem: RowLayout {
                    Kirigami.Icon {
                        source: page.finishedOpen ? "arrow-down" : "arrow-right"
                        isMask: true
                        color: Brand.tealInk(page.dark)
                        implicitWidth: Kirigami.Units.iconSizes.small
                        implicitHeight: implicitWidth
                    }
                    QQC2.Label { text: toggle.text; color: Brand.tealInk(page.dark); font.bold: true }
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
