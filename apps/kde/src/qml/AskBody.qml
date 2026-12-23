import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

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
    /// Whether typing here is kept as the draft.
    property bool live: true
    signal fieldKey(var event, var field)
    /// The first field for an own answer, or null.
    function firstField() { return rows.count > 0 ? rows.itemAt(0).field : null }
    spacing: Kirigami.Units.largeSpacing

    QQC2.Label {
        objectName: body.prefix + "questionAsker"
        visible: !!body.card.asker
        Layout.fillWidth: true
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        text: "Asked by the " + (body.card.asker || "") + " subagent"
        color: body.colors.quiet
        font: Kirigami.Theme.smallFont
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
        font: Kirigami.Theme.defaultFont
        selectionColor: Kirigami.Theme.highlightColor
        selectedTextColor: Kirigami.Theme.highlightedTextColor
    }
    Rectangle {
        visible: !!body.card.detail
        Layout.fillWidth: true
        implicitHeight: detail.implicitHeight + Kirigami.Units.smallSpacing * 2
        radius: Kirigami.Units.cornerRadius
        color: body.colors.box
        border.color: body.colors.edge
        TextEdit {
            id: detail
            objectName: body.prefix + "questionDetail"
            anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.smallSpacing }
            readOnly: true
            selectByMouse: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
            text: body.card.detail || ""
            color: body.colors.text
            font.family: "monospace"
            selectionColor: Kirigami.Theme.highlightColor
            selectedTextColor: Kirigami.Theme.highlightedTextColor
        }
    }

    Repeater {
        id: rows
        model: body.card.questions || []
        delegate: ColumnLayout {
            id: one
            required property var modelData
            required property int index
            readonly property alias field: own
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                visible: text !== ""
                Layout.fillWidth: true
                textFormat: Text.PlainText
                elide: Text.ElideRight
                text: [one.modelData.header, one.modelData.multi ? "Pick any number" : ""].filter(t => t !== "").join(" - ")
                color: body.colors.accent
                font.bold: true
            }
            QQC2.Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                visible: text !== body.heading
                text: one.modelData.question
                color: body.colors.text
                font.bold: true
            }
            Repeater {
                model: one.modelData.options
                delegate: QQC2.AbstractButton {
                    id: option
                    required property var modelData
                    required property int index
                    readonly property bool chosen: app.question.revision >= 0 && app.question.pickedFor(body.agentId, one.index, modelData.label)
                    objectName: body.prefix + "option_" + one.index + "_" + index
                    Layout.fillWidth: true
                    enabled: !!body.controls.choicesEnabled
                    activeFocusOnTab: true
                    padding: Kirigami.Units.smallSpacing * 1.5
                    // Not `text`, where "&" would make an Alt shortcut of the agent's words.
                    Accessible.name: modelData.label + (modelData.description ? ". " + modelData.description : "")
                    Accessible.checkable: !body.controls.sendsOnPick
                    Accessible.checked: chosen
                    property string clicked
                    onPressed: clicked = body.card.key
                    onClicked: app.question.pickFor(body.agentId, one.index, index, clicked)
                    background: Rectangle {
                        radius: Kirigami.Units.cornerRadius
                        color: option.hovered && option.enabled ? Qt.tint(body.colors.box, Qt.rgba(0.96, 0.45, 0, 0.14)) : body.colors.box
                        border.width: option.chosen || option.visualFocus ? 2 : 1
                        border.color: option.visualFocus ? Kirigami.Theme.focusColor : option.chosen ? Brand.signalOrange : body.colors.edge
                    }
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.largeSpacing
                        // A radio or a check box; an arrow where the click answers at once.
                        Rectangle {
                            visible: !body.controls.sendsOnPick
                            Layout.alignment: Qt.AlignTop
                            implicitWidth: Kirigami.Units.iconSizes.small
                            implicitHeight: implicitWidth
                            radius: one.modelData.multi ? 3 : width / 2
                            color: option.chosen ? Brand.signalOrange : "transparent"
                            border.width: 1
                            border.color: option.chosen ? Brand.signalOrange : body.colors.quiet
                            Kirigami.Icon { anchors.fill: parent; anchors.margins: 2; visible: option.chosen; source: "checkmark"; isMask: true; color: Brand.carbon }
                        }
                        Kirigami.Icon {
                            visible: !!body.controls.sendsOnPick
                            Layout.alignment: Qt.AlignTop
                            source: "arrow-right"
                            isMask: true
                            color: body.colors.accent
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
                                color: body.colors.text
                                font.bold: true
                            }
                            QQC2.Label {
                                visible: text !== ""
                                Layout.fillWidth: true
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                text: option.modelData.description
                                color: body.colors.quiet
                                font: Kirigami.Theme.smallFont
                            }
                        }
                        QQC2.Label {
                            visible: body.numbered
                            Layout.alignment: Qt.AlignTop
                            text: option.index + 1
                            color: body.colors.quiet
                            font: Kirigami.Theme.smallFont
                        }
                    }
                }
            }
            QQC2.TextArea {
                id: own
                objectName: body.prefix + "own_" + one.index
                Layout.fillWidth: true
                enabled: !!body.controls.choicesEnabled
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.Wrap
                KeyNavigation.priority: KeyNavigation.BeforeItem
                // Tab goes on to what follows, as from a field of one line.
                Keys.onTabPressed: own.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                Keys.onBacktabPressed: own.nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                placeholderText: "Or type your own answer\u2026"
                Accessible.name: "Your own answer to: " + app.plainText(one.modelData.question)
                Component.onCompleted: text = app.question.draftOwnFor(body.agentId, one.index)
                onTextChanged: if (body.live && text !== app.question.draftOwnFor(body.agentId, one.index)) app.question.setOwnFor(body.agentId, one.index, text)
                Keys.onPressed: (event) => body.fieldKey(event, own)
                Connections {
                    target: app.question
                    function onChanged() {
                        const draft = app.question.draftOwnFor(body.agentId, one.index)
                        if (own.text !== draft) own.text = draft
                    }
                }
            }
        }
    }
}
