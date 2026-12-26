import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

SettingsPane {
    id: pane
    title: "Hosts"
    heading: "Hosts"
    sub: "Remote machines that run Switchyard Runner. Agents on a remote host appear in the sidebar tagged with its name."
    property string removeName: ""
    property string added: ""
    actions: ActionButton { objectName: "hostAdd"; kind: "primary"; icon.name: "list-add"; text: "Add host"; onClicked: adding.open() }

    Words { objectName: "hostAdded"; visible: text !== ""; text: pane.added; color: Look.toneInk("good"); wrapMode: Text.Wrap; Layout.fillWidth: true }
    Card {
        visible: app.hostCount > 0
        Repeater {
            model: app.hosts
            delegate: ColumnLayout {
                id: host
                required property int index
                required property string name
                required property string sshTarget
                required property string daemonVersion
                required property string status
                required property string updateCommand
                required property bool hasPrograms // an older Core cannot choose them
                required property string claudePath
                required property string codexPath
                required property string opencodePath
                Layout.fillWidth: true
                spacing: 0
                Rectangle { visible: host.index > 0; Layout.fillWidth: true; Layout.leftMargin: Look.l; Layout.rightMargin: Look.l; implicitHeight: 1; color: Look.line }
                SettingRow {
                    label: host.name
                    hint: (host.name === "local" ? "This machine" : host.sshTarget) + (host.daemonVersion !== "" ? ", Core " + host.daemonVersion : "")
                    iconName: host.name === "local" ? "computer" : "network-server"
                    Pill {
                        dotted: true
                        tone: host.status === "connected" ? "good" : host.status === "connecting" || host.status === "needs_update" ? "attention" : "bad"
                        text: host.status === "connected" ? "Connected" : host.status === "connecting" ? "Connecting" : host.status === "needs_update" ? "Needs update" : "Disconnected"
                    }
                    ActionButton { objectName: "hostPrograms-" + host.name; visible: host.name !== "local" && host.hasPrograms; text: "Programs\u2026"; Accessible.name: "Programs on " + host.name; onClicked: programs.show(host.name, host.sshTarget, host.claudePath, host.codexPath, host.opencodePath) }
                    ActionButton { objectName: "hostRemove-" + host.name; visible: host.name !== "local"; kind: "danger"; icon.name: "edit-delete"; tip: "Remove " + host.name; onClicked: { pane.removeName = host.name; confirm.open() } }
                }
                ColumnLayout {
                    visible: host.status === "needs_update" || host.updateCommand !== ""
                    Layout.fillWidth: true
                    Layout.leftMargin: Look.l
                    Layout.rightMargin: Look.l
                    Layout.bottomMargin: Look.m
                    spacing: Look.xs
                    Words { visible: host.status === "needs_update"; text: "Update Switchyard on this computer"; font.weight: Font.Medium; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    Words { visible: host.updateCommand !== ""; text: "Run this on this computer:"; quiet: true }
                    // Read-only but selectable: the owner copies the command as it is.
                    TextEdit { visible: host.updateCommand !== ""; text: host.updateCommand; readOnly: true; selectByMouse: true; font.family: "monospace"; font.pixelSize: Look.size(13); color: Look.ink; selectionColor: Brand.signalOrange; selectedTextColor: Brand.carbon; wrapMode: TextEdit.Wrap; Layout.fillWidth: true }
                }
            }
        }
    }
    EmptyNote { visible: app.hostCount === 0 && app.loadErrors.hosts === undefined; Layout.fillWidth: true; title: "No hosts." }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.hosts !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load hosts: " + app.loadErrors.hosts)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }

    // Connecting to the computer takes a while: the button says so and cannot be pressed again.
    SyDialog {
        id: adding
        objectName: "hostAddDialog"
        title: "Add a host"
        preferredWidth: Look.size(520)
        property string error: ""
        property bool busy: false
        readonly property bool dirty: opened && (hostName.text !== "" || target.text !== "")
        onDirtyChanged: app.setUnsavedSettings("The host you are adding", dirty)
        onOpened: { error = ""; pane.added = ""; if (!busy) { hostName.text = ""; target.text = "" } hostName.forceActiveFocus() }
        function add() {
            if (busy || hostName.text.trim() === "" || target.text.trim() === "") return
            const name = hostName.text.trim()
            busy = true
            error = ""
            app.call("hosts.add", { name: name, ssh_target: target.text.trim() }, function(ok, r, m) {
                adding.busy = false
                if (!ok) { adding.error = m; return }
                pane.added = "Added " + name
                adding.close()
            })
        }
        ColumnLayout {
            spacing: Look.m
            Labeled {
                label: "Name"
                EntryField { id: hostName; objectName: "hostAddName"; Layout.fillWidth: true; readOnly: adding.busy; placeholderText: "Name, for example debian-box"; Accessible.name: "Name"; onAccepted: adding.add() }
            }
            Labeled {
                label: "SSH target"
                EntryField { id: target; objectName: "hostAddTarget"; Layout.fillWidth: true; readOnly: adding.busy; mono: true; placeholderText: "user@host or an ssh config alias"; Accessible.name: "SSH target"; onAccepted: adding.add() }
            }
            RowLayout {
                visible: adding.busy
                spacing: Look.s
                Words { objectName: "hostAddProgress"; text: "Connecting to the computer\u2026"; quiet: true }
            }
            Words { objectName: "hostAddError"; visible: text !== ""; text: adding.error; color: Look.toneInk("bad"); wrapMode: Text.Wrap; Layout.fillWidth: true }
        }
        footer: DialogButtons {
            objectName: "hostAddButtons"
            acceptText: "Add host"
            busy: adding.busy
            acceptEnabled: hostName.text.trim() !== "" && target.text.trim() !== ""
            onRejected: adding.close()
            onAccepted: adding.add()
        }
    }

    // Core asks that computer whether the paths can be used before it saves them.
    SyDialog {
        id: programs
        property string host: ""
        property string sshTarget: ""
        property string error: ""
        property bool busy: false
        title: "Programs on " + host
        preferredWidth: Look.size(520)
        /// hosts.check's answer for this computer: null while it is asked, or why it could not be.
        property var check: null
        property string checkError: ""
        function show(name, ssh, claude, codex, openCode) {
            host = name; sshTarget = ssh; hostClaude.text = claude; hostCodex.text = codex; hostOpenCode.text = openCode; error = ""
            check = null
            checkError = ""
            open()
            if (!app.kindsSupported) return
            app.call("hosts.check", { name: name }, function(ok, r, m) {
                if (programs.host !== name) return
                if (ok) programs.check = r
                else programs.checkError = m
            })
        }
        function checkLine(kind) {
            const cli = (check.clis || []).find(c => c.agent === kind.wire)
            if (!cli) return kind.name + ": " + (check.connected ? "Update Switchyard on this computer" : "not known, the computer is not connected")
            if (cli.problem) return kind.name + ": " + cli.problem
            if (!cli.found) return kind.name + ": not found"
            return kind.name + ": " + [cli.version, cli.path].filter(v => !!v).join(", ")
        }
        ColumnLayout {
            spacing: Look.m
            Words { text: "Full paths on that computer. Used from the next start of an agent."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Labeled {
                label: "Claude Code"
                EntryField { id: hostClaude; objectName: "hostClaudeField"; Layout.fillWidth: true; mono: true; placeholderText: "Found automatically"; Accessible.name: "Claude Code program" }
            }
            Labeled {
                label: "Codex"
                EntryField { id: hostCodex; objectName: "hostCodexField"; Layout.fillWidth: true; mono: true; placeholderText: "Found automatically"; Accessible.name: "Codex program" }
            }
            Labeled {
                visible: app.kindsSupported
                label: "OpenCode"
                EntryField { id: hostOpenCode; objectName: "hostOpencodeField"; Layout.fillWidth: true; mono: true; placeholderText: "Found automatically"; Accessible.name: "OpenCode program" }
            }
            ColumnLayout {
                visible: app.kindsSupported
                Layout.fillWidth: true
                spacing: Look.xs
                Words { text: "What is there now"; font.weight: Font.DemiBold }
                Words { visible: programs.check === null; text: programs.checkError !== "" ? programs.checkError : "Looking\u2026"; quiet: true; small: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
                Repeater {
                    model: programs.check !== null ? app.agentKinds : []
                    Words {
                        required property var modelData
                        objectName: "hostCheck_" + modelData.wire
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        quiet: true
                        small: true
                        text: programs.checkLine(modelData)
                    }
                }
            }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: programs.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(programs.error) }
            DialogButtons {
                objectName: "hostProgramsButtons"
                acceptText: "Save"
                busy: programs.busy
                onRejected: programs.close()
                onAccepted: {
                    programs.busy = true
                    const request = { name: programs.host, ssh_target: programs.sshTarget, claude_path: hostClaude.text.trim(), codex_path: hostCodex.text.trim() }
                    if (app.kindsSupported) request.opencode_path = hostOpenCode.text.trim()
                    app.call("hosts.add", request,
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
            spacing: Look.l
            Words { text: "Remove the host \"" + pane.removeName + "\"? Nothing is stored on the remote machine, but its agents disappear from the list."; wrapMode: Text.Wrap; Layout.fillWidth: true }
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
