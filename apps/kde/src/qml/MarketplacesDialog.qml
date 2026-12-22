import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Plugin marketplaces per CLI: list, add and remove.
SyDialog {
    id: dialog
    title: "Marketplaces"
    preferredWidth: Kirigami.Units.gridUnit * 38
    property string error: ""
    property bool busy: false
    onOpened: { error = ""; source.text = "" }

    function run(method, params) {
        busy = true
        app.call(method, params, function(ok, r, m) { dialog.busy = false; dialog.error = ok ? "" : m })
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
                QQC2.ToolButton {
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
            QQC2.ComboBox { id: cli; model: ["Claude Code", "Codex"] }
            QQC2.TextField { id: source; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "owner/repo or a Git URL" }
            QQC2.Button {
                objectName: "addMarketplaceButton"
                text: "Add"
                icon.name: "list-add"
                enabled: source.text.trim() !== "" && !dialog.busy
                onClicked: { dialog.run("marketplaces.add", { agent: cli.currentIndex === 1 ? "codex" : "claude", source: source.text.trim() }); source.text = "" }
            }
        }
        Kirigami.InlineMessage { Layout.fillWidth: true; visible: dialog.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(dialog.error) }
        RowLayout {
            Layout.fillWidth: true
            Item { Layout.fillWidth: true }
            QQC2.Button { text: "Close"; onClicked: dialog.close() }
        }
    }
}
