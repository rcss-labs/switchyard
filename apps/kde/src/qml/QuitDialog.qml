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
    property string reason: "app_quit"
    readonly property bool updating: reason === "update"
    readonly property int count: agents.length
    property bool answered: false
    title: updating ? "Update now?" : "Quit Switchyard?"
    preferredWidth: Kirigami.Units.gridUnit * 30
    onOpened: answered = false
    onClosed: if (!answered) app.cancelQuit()

    function ask(names, why) { agents = names; reason = why; open() }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            objectName: "quitMessage"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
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
            objectName: "quitAfter"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            text: "When you open Switchyard again, they come back with their conversation. Press Continue to let them go on."
        }
        RowLayout {
            Layout.fillWidth: true
            Item { Layout.fillWidth: true }
            QQC2.Button { objectName: "quitCancel"; text: "Cancel"; onClicked: dialog.close() }
            PrimaryButton { objectName: "quitConfirm"; text: dialog.updating ? "Update" : "Quit"; onClicked: { dialog.answered = true; dialog.close(); app.confirmQuit() } }
        }
    }
}
