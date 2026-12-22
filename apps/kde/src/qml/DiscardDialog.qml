import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SyDialog {
    id: dialog
    property var agent: ({})
    property bool busy: false
    readonly property bool scratch: agent.isScratch === true
    title: scratch ? "Finish and discard" : "Discard this agent"
    onOpened: error.text = ""
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: dialog.scratch ? "This ends \"" + (dialog.agent.name || "") + "\" and deletes its scratch folder " + (dialog.agent.path || "") + ". It cannot be undone."
                : "\"" + (dialog.agent.name || "") + "\" never started. This removes it and its worktree. It cannot be undone."
        }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        DialogButtons {
            objectName: "discardButtons"
            acceptText: "Discard agent"
            destructive: true
            busy: dialog.busy
            onRejected: dialog.close()
            onAccepted: {
                dialog.busy = true
                app.call("sessions.discard", { id: dialog.agent.id }, function(ok, r, m) {
                    dialog.busy = false
                    if (ok) dialog.close(); else error.text = m
                })
            }
        }
    }
}
