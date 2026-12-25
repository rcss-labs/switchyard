import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// One field of a form: its label above, the input with a border and a focus ring, what is wrong with it under it.
ColumnLayout {
    id: field
    required property string name
    required property string label
    property string error: ""
    property string hint: ""
    /// What the field shows; `edited` carries what the owner typed or pasted, and `value` what is kept of it.
    property string value: ""
    property bool secret: false
    property bool revealed: false
    /// The names tests and assistive tools know the input and its Show button by; `what` is what Show shows.
    property string inputName: "connector" + name.charAt(0).toUpperCase() + name.slice(1)
    property string revealName: "connectorReveal"
    property string what: "token"
    property alias placeholder: input.placeholderText
    property alias readOnly: input.readOnly
    property alias input: input
    signal edited(string text)
    signal leftField()
    signal submitted()

    Layout.fillWidth: true
    spacing: Look.xs
    onValueChanged: sync()
    function sync() {
        if (input.text === value) return
        const at = input.cursorPosition - (input.text.length - value.length)
        input.text = value
        input.cursorPosition = Math.max(0, Math.min(at, value.length))
    }
    function take() { input.forceActiveFocus(); input.selectAll() }

    Words { objectName: "connectorLabel-" + field.name; text: field.label; font.weight: Font.DemiBold }
    RowLayout {
        Layout.fillWidth: true
        spacing: Look.xs
        EntryField {
            id: input
            objectName: field.inputName
            readonly property bool refused: field.error !== ""
            Layout.fillWidth: true
            horizontalAlignment: TextInput.AlignLeft
            echoMode: field.secret && !field.revealed ? TextInput.Password : TextInput.Normal
            passwordMaskDelay: 0
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
            Accessible.name: field.label
            Accessible.description: field.error
            Accessible.passwordEdit: field.secret
            background: Rectangle {
                radius: Look.radius
                color: Look.card
                border.width: input.activeFocus || input.refused ? 2 : 1
                border.color: input.refused ? Look.toneInk("bad") : input.activeFocus ? Look.focus : Look.edge
            }
            onTextEdited: {
                field.edited(text)
                field.sync()
            }
            onActiveFocusChanged: if (!activeFocus) field.leftField()
            onAccepted: field.submitted()
            Component.onCompleted: text = field.value
        }
        ActionButton {
            objectName: field.secret ? field.revealName : ""
            visible: field.secret
            enabled: !input.readOnly && input.text !== ""
            text: field.revealed ? "Hide" : "Show"
            Accessible.name: (field.revealed ? "Hide the " : "Show the ") + field.what
            onClicked: { field.revealed = !field.revealed; input.forceActiveFocus() }
        }
    }
    Words { Layout.fillWidth: true; visible: field.hint !== ""; wrapMode: Text.Wrap; text: field.hint; quiet: true }
    Words {
        objectName: "connectorError-" + field.name
        Layout.fillWidth: true
        visible: field.error !== ""
        wrapMode: Text.Wrap
        text: field.error === "" ? "" : "\u25b2 " + field.error
        color: Look.toneInk("bad")
    }
}
