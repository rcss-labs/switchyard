import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Graduate a scratch agent into a new repo: on this computer, or on the one it runs on (design 6.3).
SyDialog {
    id: dialog
    property var agent: ({})
    property bool busy: false
    title: "Graduate to repo"
    function slug(text) { return (text || "agent").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "agent" }
    readonly property bool remote: !!agent.host && agent.host !== "local"
    onOpened: { buttons.error = ""; dest.text = (remote ? "~" : (app.settings.graduate_root || "~/IdeaProjects")) + "/" + slug(agent.name) }
    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: dialog.remote
                  ? "The scratch folder moves to a new repo on " + app.plainText(agent.host) + ", keeps its history and gets an import commit. The destination is a path on that computer; ~ is fine. Adding a remote or pushing are separate steps."
                  : "The scratch folder moves to a new local repo, keeps its history and gets an import commit. Adding a remote or pushing are separate steps."
        }
        LabeledField {
            label: dialog.remote ? "Destination on " + app.plainText(dialog.agent.host) : "Destination"
            RowLayout {
                spacing: Look.s
                EntryField { id: dest; objectName: "graduateDestination"; Layout.fillWidth: true; mono: true; Accessible.name: "Destination" }
                // Only a folder of this computer can be chosen here.
                ActionButton { objectName: "graduateBrowse"; visible: !dialog.remote; text: "Browse\u2026"; icon.name: "document-open-folder"; onClicked: chooser.open() }
            }
        }
    }
    // The chosen folder takes the new repo in it, under the agent's name.
    FolderDialog { id: chooser; onAccepted: dest.text = decodeURIComponent(selectedFolder.toString().replace("file://", "")) + "/" + dialog.slug(dialog.agent.name) }
    footer: DialogButtons {
        id: buttons
        objectName: "graduateButtons"
        acceptText: "Graduate"
        acceptEnabled: dest.text.trim() !== ""
        busy: dialog.busy
        onRejected: dialog.close()
        onAccepted: {
            dialog.busy = true
            app.call("sessions.graduate", { id: dialog.agent.id, destination: dest.text.trim() }, function(ok, r, m) {
                dialog.busy = false
                if (ok) dialog.close(); else buttons.error = app.plainText(m)
            })
        }
    }
}
