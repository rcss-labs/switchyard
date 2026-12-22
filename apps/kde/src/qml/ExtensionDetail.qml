import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One skill or plugin: facts, the actions it allows, its files, the parent plugin and its rendered Markdown.
QQC2.ScrollView {
    id: detail
    property var ext: null
    signal changeRequested(string action, var ext)
    signal selectRequested(string id)

    property var info: null          // extensions.get result
    property string error: ""
    property bool loading: false

    function cliName(agent) { return agent === "codex" ? "Codex" : "Claude Code" }
    function scopeName(scope) { return ({ user: "User", project: "Project", local: "Local", plugin: "From a plugin", builtin: "Built in" })[scope] || scope }
    // Values wrap at what is left of the pane after the label column, so the pane never grows wider than its viewport.
    readonly property real valueWidth: Math.max(Kirigami.Units.gridUnit * 10, detail.availableWidth - Kirigami.Units.gridUnit * 14)
    readonly property var runsCode: ext && ext.runs_code ? ext.runs_code : []

    function load() {
        info = null; error = ""
        if (!ext) return
        loading = true
        const id = ext.id
        app.call("extensions.get", { id: id }, function(ok, r, m) {
            if (!detail.ext || detail.ext.id !== id) return
            loading = false
            if (!ok) { error = m; return }
            info = r
        })
    }
    onExtChanged: load()
    Connections { target: app; function onExtensionsChanged() { detail.load() } }

    ColumnLayout {
        width: detail.availableWidth
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading { textFormat: Text.PlainText; level: 2; text: detail.ext ? detail.ext.name : ""; Layout.fillWidth: true; elide: Text.ElideRight }
            QQC2.Button {
                objectName: "toggleButton"
                visible: detail.ext !== null
                enabled: detail.ext && detail.ext.can_toggle
                text: detail.ext && detail.ext.enabled ? "Turn off" : "Turn on"
                icon.name: detail.ext && detail.ext.enabled ? "media-playback-pause" : "media-playback-start"
                onClicked: detail.changeRequested(detail.ext.enabled ? "disable" : "enable", detail.ext)
            }
            QQC2.Button {
                objectName: "updateButton"
                visible: detail.ext !== null && detail.ext.kind === "plugin"
                text: "Update"
                icon.name: "view-refresh"
                onClicked: detail.changeRequested("update", detail.ext)
            }
            QQC2.Button {
                objectName: "removeButton"
                visible: detail.ext !== null
                enabled: detail.ext && detail.ext.can_remove
                text: "Remove..."
                icon.name: "edit-delete"
                onClicked: detail.changeRequested("remove", detail.ext)
            }
        }
        QQC2.Label {
            textFormat: Text.PlainText
            visible: detail.ext && !detail.ext.can_toggle
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.75
            text: "The " + (detail.ext ? detail.cliName(detail.ext.agent) : "") + " CLI offers no way to switch this on or off."
        }
        QQC2.Label {
            textFormat: Text.PlainText
            visible: detail.ext && !detail.ext.can_remove
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.75
            text: detail.ext && detail.ext.scope === "plugin" ? "It is part of a plugin. Remove the plugin to remove it." : "This cannot be removed from here."
        }
        Kirigami.InlineMessage {
            objectName: "runsCodeWarning"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: detail.runsCode.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText("Runs code outside the agent's sandbox, with your access: " + detail.runsCode.join(", ").replace("mcp_servers", "MCP servers"))
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Description:"; text: detail.ext ? detail.ext.description : ""; wrapMode: Text.Wrap; Layout.maximumWidth: detail.valueWidth }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "CLI:"; text: detail.ext ? detail.cliName(detail.ext.agent) : "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Kind:"; text: detail.ext ? (detail.ext.kind === "plugin" ? "Plugin" : "Skill") : "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Scope:"; text: detail.ext ? detail.scopeName(detail.ext.scope) : "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "State:"; text: detail.ext ? (detail.ext.enabled ? "On" : "Off") : "" }
            QQC2.Label { textFormat: Text.PlainText; visible: detail.ext && !!detail.ext.version; Kirigami.FormData.label: "Version:"; text: detail.ext ? (detail.ext.version || "") : "" }
            QQC2.Label { textFormat: Text.PlainText; visible: detail.ext && !!detail.ext.source; Kirigami.FormData.label: "Source:"; text: detail.ext ? (detail.ext.source || "") : "" }
            QQC2.Label { textFormat: Text.PlainText; Kirigami.FormData.label: "Path:"; text: detail.ext ? detail.ext.path : ""; font.family: "monospace"; wrapMode: Text.WrapAnywhere; Layout.maximumWidth: detail.valueWidth }
            QQC2.Label {
                visible: detail.ext && !!detail.ext.plugin_id
                Kirigami.FormData.label: "Part of plugin:"
                text: "<a href=\"plugin\">" + (detail.ext && detail.ext.plugin_id ? detail.ext.plugin_id.split(":").pop() : "") + "</a>"
                textFormat: Text.StyledText
                onLinkActivated: detail.selectRequested(detail.ext.plugin_id)
            }
        }

        QQC2.BusyIndicator { visible: detail.loading; running: visible; Layout.alignment: Qt.AlignHCenter }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: detail.error !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load details: " + detail.error)
            actions: Kirigami.Action { text: "Retry"; onTriggered: detail.load() }
        }

        ColumnLayout {
            visible: detail.info !== null && detail.info.skills.length > 0
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            Kirigami.Heading { level: 4; text: "Skills in this plugin" }
            Repeater {
                model: detail.info ? detail.info.skills : []
                QQC2.Label {
                    required property var modelData
                    text: "<a href=\"skill\">" + modelData.name + "</a>" + (modelData.enabled ? "" : " (off)") + " - " + modelData.description
                    textFormat: Text.StyledText
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                    onLinkActivated: detail.selectRequested(modelData.id)
                }
            }
        }
        ColumnLayout {
            visible: detail.info !== null && detail.info.files.length > 0
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            Kirigami.Heading { level: 4; text: "Files" }
            Repeater {
                model: detail.info ? detail.info.files : []
                QQC2.Label { textFormat: Text.PlainText; required property string modelData; text: modelData; font.family: "monospace"; elide: Text.ElideMiddle; Layout.fillWidth: true }
            }
        }
        ColumnLayout {
            visible: detail.info !== null && detail.info.markdown !== ""
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            Kirigami.Heading { textFormat: Text.PlainText; level: 4; text: detail.ext && detail.ext.kind === "plugin" ? "README" : "SKILL.md" }
            Rectangle {
                Layout.fillWidth: true
                implicitHeight: md.implicitHeight + Kirigami.Units.largeSpacing
                color: Kirigami.Theme.alternateBackgroundColor
                radius: Kirigami.Units.cornerRadius
                MarkdownView { id: md; width: parent.width; markdown: detail.info ? detail.info.markdown : "" }
            }
        }
    }
}
