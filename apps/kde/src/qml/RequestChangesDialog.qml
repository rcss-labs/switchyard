import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SyDialog {
    id: dialog
    property var agent: ({})
    title: "Request changes to the plan"
    property bool busy: false
    onOpened: { note.text = ""; error.text = "" }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { text: "What should the agent change?"; Layout.fillWidth: true }
        QQC2.TextArea { id: note; Layout.fillWidth: true; Layout.preferredHeight: Kirigami.Units.gridUnit * 7; wrapMode: TextEdit.Wrap; placeholderText: "For example: split step 2 into two PRs" }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        DialogButtons {
            acceptText: "Send to agent"
            acceptEnabled: note.text.trim() !== ""
            busy: dialog.busy
            onRejected: dialog.close()
            onAccepted: {
                dialog.busy = true
                app.call("sessions.request_plan_changes", { id: dialog.agent.id, note: note.text }, function(ok, r, m) {
                    dialog.busy = false
                    if (ok) dialog.close(); else error.text = m
                })
            }
        }
    }
}
