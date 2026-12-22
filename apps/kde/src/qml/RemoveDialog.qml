import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The one question asked before finished agents leave the list. Nothing is deleted and nothing is stopped.
SyDialog {
    id: dialog
    property var ids: []
    property var prompt: ({ title: "", message: "", button: "Remove from list" })
    property bool busy: false
    function ask(agentIds) {
        ids = agentIds
        prompt = app.removalPrompt(agentIds)
        open()
    }
    title: "Remove from list"
    onOpened: error.text = ""
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            objectName: "removePromptTitle"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            font.bold: true
            text: dialog.prompt.title
        }
        QQC2.Label {
            objectName: "removePromptMessage"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: dialog.prompt.message
        }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        DialogButtons {
            objectName: "removeButtons"
            acceptText: dialog.prompt.button
            busy: dialog.busy
            onRejected: dialog.close()
            onAccepted: {
                dialog.busy = true
                app.removeAgents(dialog.ids, function(ok, removed, message) {
                    dialog.busy = false
                    if (ok) dialog.close(); else error.text = app.plainText(message)
                })
            }
        }
    }
}
