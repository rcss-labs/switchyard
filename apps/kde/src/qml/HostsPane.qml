import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "Hosts"
    admin: true
    showSave: false
    property string removeName: ""

    QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.75; text: "Remote machines that run Switchyard Runner. Agents on a remote host appear in the sidebar tagged with its name." }
    Repeater {
        model: app.hosts
        delegate: Rectangle {
            required property string name
            required property string sshTarget
            required property string daemonVersion
            required property string status
            required property string updateCommand
            required property bool hasPrograms // an older Core cannot choose them
            required property string claudePath
            required property string codexPath
            Layout.fillWidth: true
            implicitHeight: hr.implicitHeight + Kirigami.Units.largeSpacing * 2
            radius: Kirigami.Units.cornerRadius
            color: Kirigami.Theme.alternateBackgroundColor
            RowLayout {
                id: hr
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.largeSpacing }
                Rectangle { implicitWidth: Kirigami.Units.gridUnit * 0.7; implicitHeight: implicitWidth; radius: width / 2; color: status === "connected" ? Kirigami.Theme.positiveTextColor : status === "connecting" || status === "needs_update" ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.negativeTextColor }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    QQC2.Label { textFormat: Text.PlainText; text: name; font.bold: true }
                    QQC2.Label { textFormat: Text.PlainText; text: (name === "local" ? "This machine" : sshTarget) + (daemonVersion !== "" ? ", Core " + daemonVersion : ""); opacity: 0.75; elide: Text.ElideRight; Layout.fillWidth: true }
                    QQC2.Label { visible: updateCommand !== ""; textFormat: Text.PlainText; text: "Run this on this computer:"; opacity: 0.75 }
                    // Read-only but selectable: the owner copies the command as it is.
                    TextEdit { visible: updateCommand !== ""; text: updateCommand; readOnly: true; selectByMouse: true; font.family: "monospace"; color: Kirigami.Theme.textColor; selectedTextColor: Kirigami.Theme.highlightedTextColor; selectionColor: Kirigami.Theme.highlightColor; wrapMode: TextEdit.Wrap; Layout.fillWidth: true }
                }
                QQC2.Label { textFormat: Text.PlainText; text: status === "connected" ? "Connected" : status === "connecting" ? "Connecting" : status === "needs_update" ? "Update Switchyard on this computer" : "Disconnected" }
                QQC2.Button { objectName: "hostPrograms-" + name; visible: name !== "local" && hasPrograms; text: "Programs..."; onClicked: programs.show(name, sshTarget, claudePath, codexPath) }
                QQC2.Button { visible: name !== "local"; text: "Remove..."; icon.name: "edit-delete"; onClicked: { pane.removeName = name; confirm.open() } }
            }
        }
    }
    QQC2.Label { visible: app.hostCount === 0 && app.loadErrors.hosts === undefined; text: "No hosts."; opacity: 0.75 }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.hosts !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load hosts: " + app.loadErrors.hosts)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    Kirigami.Heading { level: 4; text: "Add a host" }
    RowLayout {
        Layout.fillWidth: true
        QQC2.TextField { id: hostName; Layout.preferredWidth: Kirigami.Units.gridUnit * 10; placeholderText: "Name, for example debian-box" }
        QQC2.TextField { id: target; Layout.fillWidth: true; placeholderText: "user@host or an ssh config alias"; font.family: "monospace" }
        PrimaryButton {
            text: "Add host"
            icon.name: "list-add"
            enabled: hostName.text.trim() !== "" && target.text.trim() !== ""
            onClicked: app.call("hosts.add", { name: hostName.text.trim(), ssh_target: target.text.trim() }, function(ok, r, m) {
                pane.report(ok, ok ? "Added " + hostName.text.trim() : m)
                if (ok) { hostName.text = ""; target.text = "" }
            })
        }
    }
    QQC2.Label { textFormat: Text.PlainText; text: pane.message; color: pane.failed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor; wrapMode: Text.Wrap; Layout.fillWidth: true }

    // Core asks that computer whether the paths can be used before it saves them.
    SyDialog {
        id: programs
        property string host: ""
        property string sshTarget: ""
        property string error: ""
        property bool busy: false
        title: "Programs on " + host
        function show(name, ssh, claude, codex) { host = name; sshTarget = ssh; hostClaude.text = claude; hostCodex.text = codex; error = ""; open() }
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { text: "Full paths on that computer. Used from the next start of an agent."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Kirigami.FormLayout {
                Layout.fillWidth: true
                QQC2.TextField { id: hostClaude; objectName: "hostClaudeField"; Kirigami.FormData.label: "Claude Code:"; placeholderText: "Found automatically"; font.family: "monospace"; Layout.fillWidth: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 22 }
                QQC2.TextField { id: hostCodex; objectName: "hostCodexField"; Kirigami.FormData.label: "Codex:"; placeholderText: "Found automatically"; font.family: "monospace"; Layout.fillWidth: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 22 }
            }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: programs.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(programs.error) }
            DialogButtons {
                objectName: "hostProgramsButtons"
                acceptText: "Save"
                busy: programs.busy
                onRejected: programs.close()
                onAccepted: {
                    programs.busy = true
                    app.call("hosts.add", { name: programs.host, ssh_target: programs.sshTarget, claude_path: hostClaude.text.trim(), codex_path: hostCodex.text.trim() },
                        function(ok, r, m) { programs.busy = false; if (ok) programs.close(); else programs.error = m })
                }
            }
        }
    }
    SyDialog {
        id: confirm
        title: "Remove host"
        property string error: ""
        onOpened: error = ""
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; text: "Remove the host \"" + pane.removeName + "\"? Nothing is stored on the remote machine, but its agents disappear from the list."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: confirm.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(confirm.error) }
            DialogButtons {
                acceptText: "Remove"
                destructive: true
                onRejected: confirm.close()
                onAccepted: app.call("hosts.remove", { name: pane.removeName }, function(ok, r, m) { if (ok) confirm.close(); else confirm.error = m })
            }
        }
    }
}
