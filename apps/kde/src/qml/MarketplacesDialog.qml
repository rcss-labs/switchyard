import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Plugin marketplaces per CLI: list, add and remove.
SyDialog {
    id: dialog
    title: "Marketplaces"
    preferredWidth: Look.size(660)
    property string error: ""
    property bool busy: false
    onOpened: { error = ""; source.text = "" }

    function run(method, params, done) {
        busy = true
        app.call(method, params, function(ok, r, m) {
            dialog.busy = false; dialog.error = ok ? "" : m
            if (ok && done) done()
        })
    }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { visible: app.marketplaces.length === 0; text: "No marketplaces yet. Add one below to install plugins."; opacity: 0.75 }
        Repeater {
            model: app.marketplaces
            RowLayout {
                required property var modelData
                Layout.fillWidth: true
                QQC2.Label { textFormat: Text.PlainText; text: modelData.name; font.bold: true }
                QQC2.Label { textFormat: Text.PlainText; text: modelData.agent === "codex" ? "Codex" : "Claude Code"; opacity: 0.7 }
                QQC2.Label { textFormat: Text.PlainText; text: modelData.source; font.family: "monospace"; elide: Text.ElideMiddle; Layout.fillWidth: true; opacity: 0.8 }
                ActionButton {
                    kind: "ghost"
                    icon.name: "edit-delete"
                    text: "Remove"
                    enabled: !dialog.busy
                    onClicked: dialog.run("marketplaces.remove", { agent: modelData.agent, name: modelData.name })
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.s
            Dropdown { id: cli; model: ["Claude Code", "Codex"]; implicitWidth: Look.size(150); Accessible.name: "CLI" }
            EntryField { id: source; objectName: "marketplaceSource"; Layout.fillWidth: true; mono: true; placeholderText: "owner/repo or a Git URL"; Accessible.name: "Marketplace source"; onAccepted: add.clicked() }
            ActionButton {
                id: add
                objectName: "addMarketplaceButton"
                text: "Add"
                icon.name: "list-add"
                enabled: source.text.trim() !== "" && !dialog.busy
                onClicked: {
                    if (!enabled) return
                    // What was typed stays until Core has taken it.
                    dialog.run("marketplaces.add", { agent: cli.currentIndex === 1 ? "codex" : "claude", source: source.text.trim() }, function() { source.text = "" })
                }
            }
        }
    }
    footer: DialogButtons { objectName: "marketplaceButtons"; cancelText: "Close"; acceptText: ""; error: app.plainText(dialog.error); onRejected: dialog.close() }
}
