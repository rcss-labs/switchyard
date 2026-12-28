import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "N agents are working": quitting (or updating) stops them now and they are resumed next time. Quit or Cancel only.
/// A dialog that closes by itself (Escape, the window manager) counts as Cancel: nothing stops.
SyDialog {
    id: dialog
    objectName: "quitDialog"
    property var agents: []
    /// The terminals without an AI whose shell runs; quitting (or updating) ends them, and they do not come back running.
    property var shells: []
    property string reason: "app_quit"
    readonly property bool updating: reason === "update"
    readonly property int count: agents.length
    readonly property int shellCount: shells.length
    property bool answered: false
    title: updating ? "Update now?" : "Quit Switchyard?"
    preferredWidth: Look.size(520)
    onOpened: { answered = false; buttons.focusCancel() }
    onClosed: if (!answered) app.cancelQuit()

    function ask(names, why) { agents = names; shells = app.shells.openNames; reason = why; open() }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            objectName: "quitMessage"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            visible: dialog.count > 0
            text: (dialog.count === 1 ? "\u201c" + dialog.agents[0] + "\u201d is working. " + (dialog.updating ? "Updating" : "Quitting") + " stops it."
                : dialog.count + " agents are working. " + (dialog.updating ? "Updating" : "Quitting") + " stops them.")
        }
        QQC2.Label {
            objectName: "quitAgents"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            font.bold: true
            visible: dialog.count > 1
            text: dialog.agents.slice(0, 5).map(n => "\u2022 " + n).join("\n") + (dialog.count > 5 ? "\nand " + (dialog.count - 5) + " more" : "")
        }
        QQC2.Label {
            objectName: "quitShells"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            visible: dialog.shellCount > 0
            text: (dialog.shellCount === 1 ? "1 terminal is open. " : dialog.shellCount + " terminals are open. ")
                  + (dialog.updating ? "Updating" : "Quitting") + " ends what runs in " + (dialog.shellCount === 1 ? "it." : "them.")
        }
        QQC2.Label {
            objectName: "quitAfter"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            visible: dialog.count > 0
            text: "When you open Switchyard again, they come back with their conversation. Press Continue to let them go on."
        }
    }
    footer: DialogButtons {
        id: buttons
        acceptName: "quitConfirm"
        cancelName: "quitCancel"
        acceptText: dialog.updating ? "Update" : "Quit"
        // Stopping agents takes a click or Space, never a Return that was meant for something else.
        enterSubmits: false
        onRejected: dialog.close()
        onAccepted: { dialog.answered = true; dialog.close(); app.confirmQuit() }
    }
}
