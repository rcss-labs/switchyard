import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import QtQuick.Templates as T

/// One skill or plugin: facts, the actions it allows, its files, the parent plugin and its rendered Markdown.
PageBody {
    id: detail
    property var ext: null
    signal changeRequested(string action, var ext)
    signal selectRequested(string id)

    property var info: null          // extensions.get result
    property string error: ""
    property bool loading: false

    function cliName(agent) { return agent === "codex" ? "Codex" : "Claude Code" }
    function scopeName(scope) { return ({ user: "User", project: "Project", local: "Local", plugin: "From a plugin", builtin: "Built in" })[scope] || scope }
    readonly property var runsCode: ext && ext.runs_code ? ext.runs_code : []

    // What the answer of extensions.get depends on. The list is read again after every change and every notification:
    // the detail is read again only when this says that its own entry, or a skill of its plugin, is different.
    readonly property string signature: ext ? JSON.stringify([ext, app.extensions.filter(e => e.plugin_id === ext.id)]) : ""
    property string loadedId: ""
    function load() {
        error = ""
        if (!ext) { info = null; loadedId = ""; return }
        const id = ext.id
        // Another entry starts at its top; the same one keeps what it shows, and its place, while it is read again.
        if (id !== loadedId) { info = null; loadedId = id; contentY = 0 }
        loading = true
        app.call("extensions.get", { id: id }, function(ok, r, m) {
            if (!detail.ext || detail.ext.id !== id) return
            loading = false
            if (!ok) { error = m; return }
            info = r
        })
    }
    onSignatureChanged: load()

    /// A name that leads to its entry. Names come from others: plain text, never markup.
    component Link: T.AbstractButton {
        id: link
        implicitHeight: words.implicitHeight
        implicitWidth: words.implicitWidth
        hoverEnabled: true
        Accessible.role: Accessible.Link
        Accessible.name: text
        contentItem: Words { id: words; text: link.text; color: Look.toneInk("info"); font.underline: link.hovered || link.visualFocus }
    }
    component Fact: Words { wrapMode: Text.Wrap; Layout.fillWidth: true }
    component Name: Words { quiet: true; Layout.alignment: Qt.AlignTop }
    component Heading: Words { font.pixelSize: Look.size(15); font.weight: Font.DemiBold }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Look.l

        Words { text: detail.ext ? detail.ext.name : ""; Layout.fillWidth: true; font.pixelSize: Look.size(20); font.weight: Font.DemiBold; wrapMode: Text.WrapAtWordBoundaryOrAnywhere }
        // A narrow pane puts the buttons on a second line.
        Flow {
            Layout.fillWidth: true
            spacing: Look.s
            ActionButton {
                objectName: "toggleButton"
                visible: detail.ext !== null
                enabled: !!detail.ext && !!detail.ext.can_toggle
                text: detail.ext && detail.ext.enabled ? "Turn off" : "Turn on"
                icon.name: detail.ext && detail.ext.enabled ? "media-playback-pause" : "media-playback-start"
                onClicked: detail.changeRequested(detail.ext.enabled ? "disable" : "enable", detail.ext)
            }
            ActionButton {
                objectName: "updateButton"
                visible: detail.ext !== null && detail.ext.kind === "plugin"
                text: "Update"
                icon.name: "view-refresh"
                onClicked: detail.changeRequested("update", detail.ext)
            }
            ActionButton {
                objectName: "removeButton"
                visible: detail.ext !== null
                enabled: !!detail.ext && !!detail.ext.can_remove
                kind: "danger"
                text: "Remove..."
                icon.name: "edit-delete"
                onClicked: detail.changeRequested("remove", detail.ext)
            }
        }
        Words {
            visible: !!detail.ext && !detail.ext.can_toggle
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            quiet: true
            text: "The " + (detail.ext ? detail.cliName(detail.ext.agent) : "") + " CLI offers no way to switch this on or off."
        }
        Words {
            visible: !!detail.ext && !detail.ext.can_remove
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            quiet: true
            text: detail.ext && detail.ext.scope === "plugin" ? "It is part of a plugin. Remove the plugin to remove it." : "This cannot be removed from here."
        }
        Kirigami.InlineMessage {
            objectName: "runsCodeWarning"
            Layout.fillWidth: true
            visible: detail.runsCode.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText("Runs code with your access: " + detail.runsCode.join(", ").replace("mcp_servers", "MCP servers"))
        }

        GridLayout {
            Layout.fillWidth: true
            columns: 2
            columnSpacing: Look.l
            rowSpacing: Look.s
            Name { text: "Description" } Fact { text: detail.ext ? (detail.ext.description || "") : "" }
            Name { text: "CLI" } Fact { text: detail.ext ? detail.cliName(detail.ext.agent) : "" }
            Name { text: "Kind" } Fact { text: detail.ext ? (detail.ext.kind === "plugin" ? "Plugin" : "Skill") : "" }
            Name { text: "Scope" } Fact { text: detail.ext ? detail.scopeName(detail.ext.scope) : "" }
            Name { text: "State" } Fact { text: detail.ext ? (detail.ext.enabled ? "On" : "Off") : "" }
            Name { text: "Version"; visible: !!detail.ext && !!detail.ext.version } Fact { visible: !!detail.ext && !!detail.ext.version; text: detail.ext ? (detail.ext.version || "") : "" }
            Name { text: "Source"; visible: !!detail.ext && !!detail.ext.source } Fact { visible: !!detail.ext && !!detail.ext.source; text: detail.ext ? (detail.ext.source || "") : "" }
            Name { text: "Path" } Fact { text: detail.ext ? (detail.ext.path || "") : ""; font.family: "monospace"; wrapMode: Text.WrapAnywhere }
            Name { text: "Part of plugin"; visible: !!detail.ext && !!detail.ext.plugin_id }
            Link {
                visible: !!detail.ext && !!detail.ext.plugin_id
                Layout.fillWidth: true
                text: detail.ext && detail.ext.plugin_id ? detail.ext.plugin_id.split(":").pop() : ""
                onClicked: detail.selectRequested(detail.ext.plugin_id)
            }
        }

        QQC2.BusyIndicator { visible: detail.loading; running: visible; Layout.alignment: Qt.AlignHCenter }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: detail.error !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load details: " + detail.error)
            actions: Kirigami.Action { text: "Retry"; onTriggered: detail.load() }
        }

        ColumnLayout {
            visible: detail.info !== null && detail.info.skills.length > 0
            Layout.fillWidth: true
            Heading { text: "Skills in this plugin" }
            Repeater {
                model: detail.info ? detail.info.skills : []
                RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Look.s
                    Link { text: modelData.name; Layout.maximumWidth: detail.width * 0.4; onClicked: detail.selectRequested(modelData.id) }
                    Words { Layout.fillWidth: true; quiet: true; text: (modelData.enabled ? "" : "(off) ") + (modelData.description || "") }
                }
            }
        }
        ColumnLayout {
            visible: detail.info !== null && detail.info.files.length > 0
            Layout.fillWidth: true
            Heading { text: "Files" }
            Repeater {
                model: detail.info ? detail.info.files : []
                Words { required property string modelData; text: modelData; font.family: "monospace"; font.pixelSize: Look.size(13); elide: Text.ElideMiddle; Layout.fillWidth: true }
            }
        }
        ColumnLayout {
            visible: detail.info !== null && detail.info.markdown !== ""
            Layout.fillWidth: true
            Heading { text: detail.ext && detail.ext.kind === "plugin" ? "README" : "SKILL.md" }
            Rectangle {
                Layout.fillWidth: true
                implicitHeight: md.implicitHeight + Look.l
                color: Look.side
                radius: Look.cardRadius
                MarkdownView { id: md; y: Look.s; width: parent.width; markdown: detail.info ? detail.info.markdown : "" }
            }
        }
    }
}
