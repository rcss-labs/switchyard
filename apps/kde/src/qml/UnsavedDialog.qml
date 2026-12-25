import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Save your changes?" for a file with edits that are not saved. Nothing is dropped without this question.
SyDialog {
    id: dialog
    objectName: "unsavedDialog"
    property string fileName
    property bool busy: false
    property string error: ""
    signal saveRequested()
    signal discardRequested()
    signal cancelled()
    title: "Unsaved changes"
    preferredWidth: Look.size(500)
    property bool answered: false
    onOpened: { answered = false; error = "" }
    onClosed: if (!answered) cancelled()
    function finish() { answered = true; close() }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "You changed " + dialog.fileName + " and did not save it. Save the changes first, or leave without them."
        }
    }
    footer: DialogButtons {
        acceptName: "unsavedSave"
        cancelName: "unsavedCancel"
        cancelText: "Keep editing"
        acceptText: "Save"
        busy: dialog.busy
        error: app.plainText(dialog.error)
        onRejected: dialog.close()
        onAccepted: dialog.saveRequested()
        ActionButton { objectName: "unsavedDiscard"; kind: "danger"; text: "Discard changes"; icon.name: "edit-delete"; enabled: !dialog.busy; onClicked: { dialog.answered = true; dialog.discardRequested(); dialog.close() } }
    }
}
