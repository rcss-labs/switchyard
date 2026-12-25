import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// Runs a step that leaves the global files (another screen, another tab) only after the edits there are saved
/// or given up on purpose. `run(step, stay)` runs it at once when nothing is unsaved, else asks first;
/// `stay` (optional) runs when the owner chooses to keep editing.
Item {
    id: guard
    property var pending: null
    property var staying: null
    function run(step, stay) {
        if (!app.toolFiles.dirty) { step(); return }
        pending = step
        staying = stay || null
        dialog.open()
    }
    function proceed() { const step = pending; pending = null; staying = null; if (step) step() }

    UnsavedDialog {
        id: dialog
        fileName: app.toolFiles.dirtyName
        onSaveRequested: { busy = true; app.toolFiles.save() }
        onDiscardRequested: { app.toolFiles.revert(); guard.proceed() }
        onCancelled: { guard.pending = null; const stay = guard.staying; guard.staying = null; if (stay) stay() }
    }
    // Quitting, or restarting after an update, asks the same question.
    Connections {
        target: app
        function onLeaveAsked() {
            guard.run(function() { if (app.unsavedWork() === "") app.confirmLeave(); else unsavedWork.ask() }, function() { app.cancelLeave() })
        }
    }
    // Templates and comments are kept only while the app runs.
    SyDialog {
        id: unsavedWork
        objectName: "unsavedWorkDialog"
        property bool answered: false
        property string what: ""
        title: "Leave and lose what you typed?"
        preferredWidth: Look.size(500)
        function ask() { what = app.unsavedWork(); answered = false; open() }
        onClosed: if (!answered) app.cancelLeave()
        onOpened: unsavedButtons.focusCancel()
        QQC2.Label { textFormat: Text.PlainText; wrapMode: Text.Wrap; text: unsavedWork.what }
        footer: DialogButtons {
            id: unsavedButtons
            destructive: true
            objectName: "unsavedWorkButtons"
            acceptText: "Discard"
            onRejected: unsavedWork.close()
            onAccepted: { unsavedWork.answered = true; unsavedWork.close(); app.confirmLeave() }
        }
    }
    Connections {
        target: app.toolFiles
        function onSaveFinished(ok) {
            if (!dialog.opened || guard.pending === null) return
            dialog.busy = false
            if (ok) { dialog.finish(); guard.proceed() }
            else dialog.error = app.toolFiles.conflict ? "The file was changed somewhere else, so nothing was saved. Go back and choose Reload or Keep editing." : app.toolFiles.saveError
        }
    }
}
