import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Graduate a scratch agent into a new local repo (design 6.3).
SyDialog {
    id: dialog
    property var agent: ({})
    property bool busy: false
    title: "Graduate to repo"
    function slug(text) { return (text || "agent").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "agent" }
    onOpened: { error.text = ""; dest.text = (app.settings.graduate_root || "~/IdeaProjects") + "/" + slug(agent.name) }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "The scratch folder moves to a new local repo, keeps its history and gets an import commit. Adding a remote or pushing are separate steps under the normal policy."
        }
        QQC2.Label { text: "Destination" }
        QQC2.TextField { id: dest; Layout.fillWidth: true; font.family: "monospace" }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        DialogButtons {
            acceptText: "Graduate"
            acceptEnabled: dest.text.trim() !== ""
            busy: dialog.busy
            onRejected: dialog.close()
            onAccepted: {
                dialog.busy = true
                app.call("sessions.graduate", { id: dialog.agent.id, destination: dest.text.trim() }, function(ok, r, m) {
                    dialog.busy = false
                    if (ok) dialog.close(); else error.text = m
                })
            }
        }
    }
}
