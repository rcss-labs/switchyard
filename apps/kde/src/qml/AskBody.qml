import QtQuick
import QtQuick.Layouts

/// What an agent asks: who asks, the text, the command, and the questions of a choice with their options. The same in
/// the orange dropdown and on the Questions page. Everything an agent wrote is shown as plain text.
ColumnLayout {
    id: body
    /// The agent that asks: the drafts and picks are its own.
    property string agentId
    property var card: ({})
    property var controls: ({})
    property var colors: ({})
    /// Before the names of the fields and options, where two of these can exist.
    property string prefix
    /// Said above already: a question with these words is not said again.
    property string heading
    /// Options show the digit that picks them.
    property bool numbered: false
    /// Single choices stand side by side where there is this much room for them.
    property bool sideBySide: false
    /// Whether typing here is kept as the draft.
    property bool live: true
    signal fieldKey(var event, var field)
    /// The first field for an own answer, or null.
    function firstField() { return rows.count > 0 ? rows.itemAt(0).field : null }
    spacing: Look.m

    Words {
        objectName: body.prefix + "questionAsker"
        visible: !!body.card.asker
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: "Asked by the " + (body.card.asker || "") + " subagent"
        color: body.colors.quiet
        small: true
    }
    TextEdit {
        objectName: body.prefix + "questionText"
        visible: text !== ""
        Layout.fillWidth: true
        readOnly: true
        selectByMouse: true
        textFormat: TextEdit.PlainText
        wrapMode: TextEdit.Wrap
        text: body.card.text || ""
        color: body.colors.text
        font.pixelSize: Look.text
        selectionColor: Brand.signalOrange
        selectedTextColor: Brand.carbon
    }
    Rectangle {
        visible: !!body.card.detail
        Layout.fillWidth: true
        implicitHeight: detail.implicitHeight + Look.s * 2
        radius: Look.radius
        color: body.colors.box
        border.color: body.colors.edge
        TextEdit {
            id: detail
            objectName: body.prefix + "questionDetail"
            anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Look.s }
            readOnly: true
            selectByMouse: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
            text: body.card.detail || ""
            horizontalAlignment: TextEdit.AlignLeft
            LayoutMirroring.enabled: false
            Component.onCompleted: app.leftToRight(textDocument)
            onTextChanged: app.leftToRight(textDocument)
            color: body.colors.text
            font.family: "monospace"
            font.pixelSize: Look.size(13)
            selectionColor: Brand.signalOrange
            selectedTextColor: Brand.carbon
        }
    }

    Repeater {
        id: rows
        model: body.card.questions || []
        delegate: ColumnLayout {
            id: one
            required property var modelData
            required property int index
            readonly property Item field: entry.area
            Layout.fillWidth: true
            spacing: Look.s

            Words {
                visible: text !== ""
                Layout.fillWidth: true
                text: [one.modelData.header, one.modelData.multi ? "Pick any number" : ""].filter(t => t !== "").join(" - ")
                color: body.colors.accent
                small: true
                font.weight: Font.DemiBold
            }
            Words {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                visible: text !== body.heading
                text: one.modelData.question
                color: body.colors.text
                font.weight: Font.DemiBold
            }
            GridLayout {
                id: choices
                Layout.fillWidth: true
                columns: body.sideBySide && !one.modelData.multi && width >= Look.size(520) && options.count > 1 ? 2 : 1
                columnSpacing: Look.m
                rowSpacing: Look.s
                Repeater {
                    id: options
                    model: one.modelData.options
                    // A single choice is an answer to press; of many, each has its box.
                    delegate: AnswerChoice {
                        id: option
                        required property var modelData
                        required property int index
                        readonly property bool multi: !!one.modelData.multi
                        readonly property bool chosen: app.question.revision >= 0 && app.question.pickedFor(body.agentId, one.index, modelData.label)
                        objectName: body.prefix + "option_" + one.index + "_" + index
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.preferredWidth: 1
                        // Words draws the agent's text as it is: "&" is no Alt shortcut there.
                        title: modelData.label
                        note: modelData.description || ""
                        enabled: !!body.controls.choicesEnabled
                        opacity: enabled ? 1 : 0.7
                        activeFocusOnTab: true
                        leftPadding: multi ? Look.xl + Look.m : 0
                        rightPadding: body.numbered ? Look.l : 0
                        Accessible.name: modelData.label + (modelData.description ? ". " + modelData.description : "")
                        Accessible.checkable: !body.controls.sendsOnPick
                        Accessible.checked: chosen
                        property string clicked
                        onPressed: clicked = body.card.key
                        onClicked: app.question.pickFor(body.agentId, one.index, index, clicked)
                        background: Rectangle {
                            radius: Look.radius + 2
                            color: option.down ? Look.pick : option.chosen ? Qt.tint(body.colors.box, Qt.alpha(Brand.signalOrange, 0.12)) : body.colors.box
                            border.width: option.chosen || option.visualFocus || (option.hovered && option.enabled) ? 2 : 1
                            border.color: option.visualFocus ? Look.focus : option.chosen || (option.hovered && option.enabled) ? Brand.signalOrange : body.colors.edge
                            Rectangle {
                                visible: option.multi
                                x: Look.m
                                anchors.verticalCenter: parent.verticalCenter
                                width: Look.l; height: width
                                radius: Look.xs
                                color: option.chosen ? Brand.signalOrange : "transparent"
                                border.width: 1
                                border.color: option.chosen ? Brand.signalOrange : body.colors.quiet
                                Glyph { anchors.fill: parent; anchors.margins: 2; visible: option.chosen; source: "checkmark"; color: Brand.carbon }
                            }
                        }
                        Words {
                            visible: body.numbered
                            anchors { right: parent.right; top: parent.top; rightMargin: Look.s; topMargin: Look.s }
                            text: option.index + 1
                            small: true
                            color: body.colors.quiet
                        }
                    }
                }
            }
            EntryArea {
                id: entry
                Component.onCompleted: area.text = app.question.draftOwnFor(body.agentId, one.index)
                Connections {
                    target: app.question
                    function onChanged() {
                        const draft = app.question.draftOwnFor(body.agentId, one.index)
                        if (entry.text !== draft) entry.text = draft
                    }
                }
                Layout.fillWidth: true
                implicitHeight: Math.min(Math.max(Look.control, area.implicitHeight + 4), Look.size(140))
                enabled: !!body.controls.choicesEnabled
                placeholderText: "Or type your own answer\u2026"
                area.objectName: body.prefix + "own_" + one.index
                area.topPadding: 6; area.bottomPadding: 6
                area.textFormat: TextEdit.PlainText
                area.Accessible.name: "Your own answer to: " + app.plainText(one.modelData.question)
                area.onTextChanged: if (body.live && area.text !== app.question.draftOwnFor(body.agentId, one.index)) app.question.setOwnFor(body.agentId, one.index, area.text)
                onKeyPressed: (event) => body.fieldKey(event, area)
            }
        }
    }
}
