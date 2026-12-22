import QtQuick

/// Runs a step that leaves the global files (another screen, another tab) only after the edits there are saved
/// or given up on purpose. `run(step)` runs it at once when nothing is unsaved, else asks first.
Item {
    id: guard
    property var pending: null
    function run(step) {
        if (!app.toolFiles.dirty) { step(); return }
        pending = step
        dialog.open()
    }
    function proceed() { const step = pending; pending = null; if (step) step() }

    UnsavedDialog {
        id: dialog
        fileName: app.toolFiles.dirtyName
        onSaveRequested: { busy = true; app.toolFiles.save() }
        onDiscardRequested: { app.toolFiles.revert(); guard.proceed() }
        onCancelled: guard.pending = null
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
