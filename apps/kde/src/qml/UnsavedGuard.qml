import QtQuick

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
        function onLeaveAsked() { guard.run(function() { app.confirmLeave() }, function() { app.cancelLeave() }) }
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
