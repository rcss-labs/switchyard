import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Confirms a change to a skill or plugin. Says plainly when it runs code outside the agent's sandbox.
SyDialog {
    id: dialog
    property string action: ""            // enable, disable, update, remove, install
    property var ext: null                // Extension, or AvailablePlugin for install
    property bool busy: false
    property string error: ""
    signal confirmed(string action, var ext)

    readonly property var runsCode: ext && ext.runs_code && ext.runs_code.length !== undefined ? ext.runs_code : []
    // A plugin offered by a marketplace may not say what it runs (null): then the honest answer is "may".
    readonly property bool codeUnknown: action === "install" && ext !== null && (ext.runs_code === null || ext.runs_code === undefined)
    readonly property bool runsCodeAction: action === "enable" || action === "install" || action === "update"
    title: ({ enable: "Turn on", disable: "Turn off", update: "Update", remove: "Remove", install: "Install" })[action] + " " + (ext ? ext.name : "")
    onOpened: { busy = false; error = "" }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        Kirigami.InlineMessage {
            objectName: "confirmRunsCode"
            Layout.fillWidth: true
            visible: dialog.runsCodeAction && (dialog.runsCode.length > 0 || dialog.codeUnknown)
            type: Kirigami.MessageType.Warning
            text: app.plainText(dialog.runsCode.length > 0
                ? "This runs " + dialog.runsCode.join(", ").replace("mcp_servers", "MCP servers") + " outside the agent's sandbox, with your access to this computer and your accounts."
                : "This plugin may run code outside the agent's sandbox. Switchyard can't tell before it's installed.")
        }
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: dialog.action === "remove" ? "Remove " + (dialog.ext ? dialog.ext.name : "") + " from " + (dialog.ext ? (dialog.ext.agent === "codex" ? "Codex" : "Claude Code") : "") + "? This also removes it outside Switchyard."
                : "This changes the CLI's own configuration, so it also applies outside Switchyard. Changing it needs your KWallet unlock."
        }
        QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.8; text: "Agents that are running pick the change up after they restart." }
        Kirigami.InlineMessage { Layout.fillWidth: true; visible: dialog.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(dialog.error) }
        DialogButtons {
            acceptText: dialog.action === "remove" ? "Remove" : (dialog.runsCode.length > 0 || dialog.codeUnknown) && dialog.runsCodeAction ? "I understand, continue" : "Continue"
            destructive: dialog.action === "remove"
            busy: dialog.busy
            onRejected: dialog.close()
            onAccepted: dialog.confirmed(dialog.action, dialog.ext)
        }
    }
}
