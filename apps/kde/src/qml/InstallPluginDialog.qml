import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Plugins offered by the configured marketplaces (extensions.available).
SyDialog {
    id: dialog
    title: "Install a plugin"
    preferredWidth: Look.size(720)
    property var plugins: []
    property string error: ""
    property bool loading: false
    signal installRequested(var plugin)

    function search() {
        loading = true
        const params = {}
        if (cli.currentIndex > 0) params.agent = cli.currentIndex === 2 ? "codex" : "claude"
        if (query.text.trim() !== "") params.query = query.text.trim()
        app.call("extensions.available", params, function(ok, r, m) {
            dialog.loading = false
            dialog.error = ok ? "" : m
            if (ok) dialog.plugins = r
        })
    }
    onOpened: { query.text = ""; search() }
    Connections { target: app; function onExtensionsChanged() { if (dialog.visible) dialog.search() } }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        RowLayout {
            Layout.fillWidth: true
            Dropdown { id: cli; model: ["All CLIs", "Claude Code", "Codex"]; implicitWidth: Look.size(150); Accessible.name: "CLI"; onActivated: dialog.search() }
            EntryField { id: query; Layout.fillWidth: true; iconName: "search"; placeholderText: "Search plugins"; Accessible.name: placeholderText; onAccepted: dialog.search(); onTextChanged: searchTimer.restart() }
            Timer { id: searchTimer; interval: 300; onTriggered: dialog.search() }
        }
        QQC2.Label {
            textFormat: Text.PlainText
            visible: !dialog.loading && dialog.error === "" && dialog.plugins.length === 0
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.75
            text: app.marketplaces.length === 0 ? "No marketplaces are configured. Add one first with Marketplaces." : "No plugins match."
        }
        QQC2.BusyIndicator { visible: dialog.loading; running: visible; Layout.alignment: Qt.AlignHCenter }
        Repeater {
            model: dialog.plugins
            RowLayout {
                required property var modelData
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    RowLayout {
                        QQC2.Label { textFormat: Text.PlainText; text: modelData.name; font.bold: true }
                        QQC2.Label { textFormat: Text.PlainText; text: modelData.version ? "v" + modelData.version : ""; opacity: 0.7 }
                        QQC2.Label { textFormat: Text.PlainText; text: (modelData.agent === "codex" ? "Codex" : "Claude Code") + " - " + modelData.marketplace; opacity: 0.7 }
                    }
                    QQC2.Label { textFormat: Text.PlainText; text: modelData.description; wrapMode: Text.Wrap; Layout.fillWidth: true; opacity: 0.85 }
                }
                QQC2.Label { visible: modelData.installed; text: "Installed"; opacity: 0.7 }
                ActionButton {
                    visible: !modelData.installed
                    text: "Install..."
                    icon.name: "download"
                    onClicked: dialog.installRequested(modelData)
                }
            }
        }
    }
    footer: DialogButtons { objectName: "installButtons"; cancelText: "Close"; acceptText: ""; error: app.plainText(dialog.error); onRejected: dialog.close() }
}
