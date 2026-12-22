import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SyDialog {
    id: dialog
    title: "Deny this request"
    signal denied(string note)
    onOpened: note.text = ""
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { text: "Optionally tell the agent why. The note is sent back to it."; wrapMode: Text.Wrap; Layout.fillWidth: true }
        QQC2.TextArea { id: note; Layout.fillWidth: true; Layout.preferredHeight: Kirigami.Units.gridUnit * 5; placeholderText: "Note (optional)"; wrapMode: TextEdit.Wrap }
        DialogButtons {
            acceptText: "Deny"
            destructive: true
            onRejected: dialog.close()
            onAccepted: { dialog.denied(note.text); dialog.close() }
        }
    }
}
