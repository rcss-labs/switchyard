import QtQuick
import QtQuick.Dialogs

/// "Choose…" beside a path of a folder on this computer.
ActionButton {
    id: button
    /// What is chosen, for the dialog's title and for screen readers.
    property string what: "folder"
    signal chosen(string path)
    text: "Choose\u2026"
    Accessible.name: "Choose the " + what
    onClicked: chooser.open()
    FolderDialog { id: chooser; title: "Choose the " + button.what; onAccepted: button.chosen(app.localPath(selectedFolder)) }
}
