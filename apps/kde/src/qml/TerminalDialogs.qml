import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// What the terminals without an AI ask: a name, a folder, and whether to end a shell that is busy.
Item {
    id: dialogs
    /// The owner chose a folder for a new terminal.
    signal chosen(string folder)
    function rename(id) { renameDialog.shellId = id; renameName.text = app.shells.nameOf(id); renameDialog.open() }
    /// Closes at once when nothing runs in the shell; otherwise asks.
    function close(id) {
        if (terminals.closeNeedsAsking(id)) { closeDialog.shellId = id; closeDialog.open() }
        else terminals.closeShell(id)
    }
    function inFolder() { folderDialog.open() }

    FolderDialog { id: folderDialog; currentFolder: "file://" + app.shells.home; onAccepted: dialogs.chosen(app.localPath(selectedFolder)) }

    SyDialog {
        id: renameDialog
        objectName: "renameTerminalDialog"
        property string shellId: ""
        title: "Rename terminal"
        onOpened: renameName.forceActiveFocus()
        EntryField {
            id: renameName
            objectName: "renameTerminalField"
            width: parent ? parent.width : implicitWidth
            Accessible.name: "Name"
            onAccepted: buttons.submit()
        }
        footer: DialogButtons {
            id: buttons
            objectName: "renameTerminalButtons"
            acceptText: "Rename"
            acceptEnabled: renameName.text.trim() !== ""
            onRejected: renameDialog.close()
            onAccepted: { app.shells.rename(renameDialog.shellId, renameName.text); renameDialog.close() }
        }
    }

    SyDialog {
        id: closeDialog
        objectName: "closeTerminalDialog"
        property string shellId: ""
        title: "Close terminal?"
        preferredWidth: Look.size(480)
        QQC2.Label {
            textFormat: Text.PlainText
            width: parent ? parent.width : implicitWidth
            wrapMode: Text.Wrap
            text: "\u201c" + app.shells.nameOf(closeDialog.shellId) + "\u201d may have a program running. Closing ends the shell and what runs in it."
        }
        footer: DialogButtons {
            objectName: "closeTerminalButtons"
            acceptText: "Close terminal"
            destructive: true
            onRejected: closeDialog.close()
            onAccepted: { terminals.closeShell(closeDialog.shellId); closeDialog.close() }
        }
    }
}
