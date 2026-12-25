import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Words for a working agent: what the owner writes, or approves, and sends by the click (app.tell).
ColumnLayout {
    id: box
    required property string key
    /// The agent the words go to; named beside Send.
    required property string receiver
    property string receiverName: ""
    property string prefill: ""
    property string fieldName: "tellText"
    readonly property string words: app.tell.revision >= 0 ? app.tell.text(key, prefill) : ""
    readonly property string problem: app.tell.revision >= 0 ? app.tell.problem(key) : ""
    readonly property bool sending: app.tell.revision >= 0 && app.tell.sending(key)
    readonly property bool sent: app.tell.revision >= 0 && app.tell.wasSent(key)
    property bool filling: false
    function fill() {
        if (area.text === words) return
        filling = true
        area.text = words
        filling = false
    }
    function take() {
        area.forceActiveFocus(Qt.OtherFocusReason)
        area.cursorPosition = area.length
    }
    onWordsChanged: fill()
    onKeyChanged: {
        fill()
        if (area.activeFocus) app.tell.typing = key
    }
    Component.onCompleted: fill()
    spacing: Kirigami.Units.smallSpacing

    QQC2.TextArea {
        id: area
        objectName: box.fieldName
        Layout.fillWidth: true
        wrapMode: TextEdit.Wrap
        textFormat: TextEdit.PlainText
        readOnly: box.sending
        placeholderText: "What should it know?"
        Accessible.name: "Words for the agent"
        onActiveFocusChanged: {
            if (activeFocus) app.tell.typing = box.key
            else if (visible && app.tell.typing === box.key) app.tell.typing = ""
        }
        onTextChanged: if (!box.filling) app.tell.setText(box.key, text, box.prefill)
    }
    RowLayout {
        Layout.fillWidth: true
        PrimaryButton {
            objectName: box.fieldName + "Send"
            text: box.sending ? "Sending\u2026" : "Send"
            enabled: !box.sending && area.text.trim() !== "" && app.connectionState === "connected"
            onClicked: app.tell.send(box.receiver, box.key, box.prefill)
        }
        QQC2.Label {
            objectName: box.fieldName + "State"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            color: box.problem !== "" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
            text: box.problem !== "" ? box.problem
                : box.sent ? "Sent. The agent takes it after what it does now."
                : "to " + box.receiverName
        }
    }
}
