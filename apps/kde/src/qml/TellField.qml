import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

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
    readonly property Item area: entry.area
    function fill() {
        if (!area || area.text === words) return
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
        if (area && area.activeFocus) app.tell.typing = key
    }
    Component.onCompleted: fill()
    spacing: Look.s

    EntryArea {
        id: entry
        Layout.fillWidth: true
        implicitHeight: Math.max(Look.size(56), Math.min(area.implicitHeight + 4, Look.size(120)))
        area.objectName: box.fieldName
        area.textFormat: TextEdit.PlainText
        readOnly: box.sending
        placeholderText: "What should it know?"
        area.Accessible.name: "Words for the agent"
        area.onActiveFocusChanged: {
            if (area.activeFocus) app.tell.typing = box.key
            else if (area.visible && app.tell.typing === box.key) app.tell.typing = ""
        }
        area.onTextChanged: if (!box.filling) app.tell.setText(box.key, area.text, box.prefill)
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: Look.m
        PrimaryButton {
            implicitHeight: Look.control
            objectName: box.fieldName + "Send"
            text: box.sending ? "Sending\u2026" : "Send"
            enabled: !box.sending && area.text.trim() !== "" && app.connectionState === "connected"
            onClicked: app.tell.send(box.receiver, box.key, box.prefill)
        }
        Words {
            objectName: box.fieldName + "State"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            color: box.problem !== "" ? Look.toneInk("bad") : Look.ink
            text: box.problem !== "" ? box.problem
                : box.sent ? "Sent. The agent takes it after what it does now."
                : "to " + box.receiverName
        }
    }
}
