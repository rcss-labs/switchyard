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
    title: updating ? "Update and stop agents?" : "Quit and stop agents?"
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
            wrapMode: Text.Wrap
            text: (dialog.count === 1 ? "1 agent is working. " : dialog.count + " agents are working. ")
                + (dialog.updating ? "Updating" : "Quitting") + (dialog.count === 1 ? " stops it now. It comes back" : " stops them now. They come back")
                + " with their conversation when Switchyard " + (dialog.updating ? "opens again" : "opens")
                + ", and " + (dialog.count === 1 ? "waits" : "wait") + " for you to press Continue."
        }
        QQC2.Label {
            objectName: "quitAgents"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            font.bold: true
            text: dialog.agents.slice(0, 8).map(n => "\u2022 " + n).join("\n") + (dialog.count > 8 ? "\n\u2022 and " + (dialog.count - 8) + " more" : "")
        }
        RowLayout {
            Layout.fillWidth: true
            Item { Layout.fillWidth: true }
            QQC2.Button { objectName: "quitCancel"; text: "Cancel"; onClicked: dialog.close() }
            PrimaryButton { objectName: "quitConfirm"; text: dialog.updating ? "Stop and update" : "Quit"; onClicked: { dialog.answered = true; dialog.close(); app.confirmQuit() } }
        }
    }
}
