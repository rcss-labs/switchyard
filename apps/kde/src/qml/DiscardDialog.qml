import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SyDialog {
    id: dialog
    property var agent: ({})
    property bool busy: false
    title: "Finish and discard"
    onOpened: error.text = ""
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "This ends \"" + (dialog.agent.name || "") + "\" and deletes its scratch folder " + (dialog.agent.path || "") + ". It cannot be undone."
        }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        DialogButtons {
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
