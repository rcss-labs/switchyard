import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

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
    readonly property var ink: Brand.status(Kirigami.Theme.backgroundColor.hslLightness < 0.5)

    Layout.fillWidth: true
    spacing: Kirigami.Units.smallSpacing
    onValueChanged: sync()
    function sync() {
        if (input.text === value) return
        const at = input.cursorPosition - (input.text.length - value.length)
        input.text = value
        input.cursorPosition = Math.max(0, Math.min(at, value.length))
    }
    function take() { input.forceActiveFocus(); input.selectAll() }

    QQC2.Label { objectName: "connectorLabel-" + field.name; textFormat: Text.PlainText; text: field.label; font.bold: true }
    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        QQC2.TextField {
            id: input
            objectName: field.inputName
            readonly property bool refused: field.error !== ""
            Layout.fillWidth: true
            horizontalAlignment: TextInput.AlignLeft
            echoMode: field.secret && !field.revealed ? TextInput.Password : TextInput.Normal
            passwordMaskDelay: 0
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
            leftPadding: Kirigami.Units.largeSpacing
            rightPadding: Kirigami.Units.largeSpacing
            implicitHeight: Kirigami.Units.gridUnit * 2
            Accessible.name: field.label
            Accessible.description: field.error
            Accessible.passwordEdit: field.secret
            background: Rectangle {
                radius: Kirigami.Units.cornerRadius
                color: Kirigami.Theme.backgroundColor
                border.width: input.activeFocus || input.refused ? 2 : 1
                border.color: input.refused ? field.ink.problem : input.activeFocus ? Kirigami.Theme.focusColor : Qt.alpha(Kirigami.Theme.textColor, 0.4)
            }
            onTextEdited: {
                field.edited(text)
                field.sync()
            }
            onActiveFocusChanged: if (!activeFocus) field.leftField()
            onAccepted: field.submitted()
            Component.onCompleted: text = field.value
        }
        QQC2.Button {
            objectName: field.secret ? field.revealName : ""
            visible: field.secret
            enabled: !input.readOnly && input.text !== ""
            text: field.revealed ? "Hide" : "Show"
            Accessible.name: (field.revealed ? "Hide the " : "Show the ") + field.what
            onClicked: { field.revealed = !field.revealed; input.forceActiveFocus() }
        }
    }
    QQC2.Label { Layout.fillWidth: true; visible: field.hint !== ""; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: field.hint; color: field.ink.quiet }
    QQC2.Label {
        objectName: "connectorError-" + field.name
        Layout.fillWidth: true
        visible: field.error !== ""
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        text: field.error === "" ? "" : "\u25b2 " + field.error
        color: field.ink.problem
    }
}
