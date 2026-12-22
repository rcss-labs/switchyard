import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Skills and plugins for Claude Code and Codex in one list (design 12.6).
Item {
    id: page
    objectName: "skillsPage"
    property string selectedId: ""
    property string changeNote: ""
    property string changeError: ""
    /// "skills" or "files": Skills & Plugins, or the global files of Claude Code and Codex.
    property string tab: "skills"
    /// Leaving the files with edits that are not saved asks first (MainView's UnsavedGuard).
    property var guard: null
    function showTab(name) {
        if (name === tab) return
        if (tab === "files" && guard) guard.run(function() { page.tab = name }); else page.tab = name
    }

    readonly property var filters: Object.assign({ cli: "", kind: "", scope: "", text: "" }, app.skillFilters)
    readonly property var shown: app.extensions.filter(function(e) {
        if (page.filters.cli && e.agent !== page.filters.cli) return false
        if (page.filters.kind && e.kind !== page.filters.kind) return false
        if (page.filters.scope && e.scope !== page.filters.scope) return false
        const q = page.filters.text.trim().toLowerCase()
        return q === "" || (e.name + " " + e.description + " " + (e.source || "")).toLowerCase().indexOf(q) >= 0
    })
    readonly property var selected: app.extensions.find(e => e.id === page.selectedId) || null

    function setFilter(key, value) {
        const next = Object.assign({}, page.filters)
        next[key] = value
        app.skillFilters = next
    }
    function reset() { app.skillFilters = { cli: "", kind: "", scope: "", text: "" } }

    function closeDialogs() { confirm.close(); marketplaces.close(); install.close() }
    function change(action, ext) { confirm.action = action; confirm.ext = ext; confirm.open() }
    function perform(action, ext) {
        let method, params
        if (action === "install") { method = "extensions.install"; params = { agent: ext.agent, name: ext.name, marketplace: ext.marketplace } }
        else if (action === "enable" || action === "disable") { method = "extensions.set_enabled"; params = { id: ext.id, enabled: action === "enable" } }
        else if (action === "update") { method = "extensions.update"; params = { id: ext.id } }
        else { method = "extensions.remove"; params = { id: ext.id } }
        confirm.busy = true
        app.call(method, params, function(ok, r, m) {
            confirm.busy = false
            if (!ok) { confirm.error = m; return }
            confirm.close()
            install.close()
            page.changeError = ""
            page.changeNote = "Done. Agents that are running pick this up after they restart."
            if (action === "remove" && page.selectedId === ext.id) page.selectedId = ""
            app.refreshExtensions()
        })
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Kirigami.Heading { level: 3; text: "Skills & Plugins" }
            Item { Layout.fillWidth: true }
            QQC2.TabBar {
                objectName: "skillsTabs"
                background: null
                currentIndex: page.tab === "files" ? 1 : 0
                QQC2.TabButton { objectName: "skillsTab"; text: "Skills & Plugins"; width: implicitWidth; onClicked: page.showTab("skills") }
                QQC2.TabButton { objectName: "filesTab"; text: "Global files"; width: implicitWidth; onClicked: page.showTab("files") }
            }
            Item { Layout.fillWidth: true }
        }
        // What Core could not read of the plugins, in plain words, above whichever tab is open.
        Kirigami.InlineMessage {
            objectName: "extensionWarnings"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: app.extensionWarnings.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText(app.extensionWarnings.join("\n"))
        }
        QQC2.Label {
            objectName: "thisComputerNote"
            visible: text !== ""
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            text: app.thisComputerNote
            opacity: 0.7
            font: Kirigami.Theme.smallFont
            wrapMode: Text.Wrap
        }
        Kirigami.Separator { Layout.fillWidth: true }

        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 1
            Layout.minimumWidth: 0
            clip: true
            currentIndex: page.tab === "files" ? 1 : 0

        ColumnLayout {
            id: skillsTab
            spacing: 0

        Flow {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.largeSpacing
            QQC2.ComboBox {
                id: cliBox
                objectName: "cliFilter"
                readonly property var values: ["", "claude", "codex"]
                model: ["All CLIs", "Claude Code", "Codex"]
                currentIndex: Math.max(0, values.indexOf(page.filters.cli))
                onActivated: page.setFilter("cli", values[currentIndex])
            }
            QQC2.ComboBox {
                objectName: "kindFilter"
                readonly property var values: ["", "plugin", "skill"]
                model: ["Plugins and skills", "Plugins", "Skills"]
                currentIndex: Math.max(0, values.indexOf(page.filters.kind))
                onActivated: page.setFilter("kind", values[currentIndex])
            }
            QQC2.ComboBox {
                objectName: "scopeFilter"
                readonly property var values: ["", "user", "project", "local", "plugin", "builtin"]
                model: ["Any scope", "User", "Project", "Local", "From a plugin", "Built in"]
                currentIndex: Math.max(0, values.indexOf(page.filters.scope))
                onActivated: page.setFilter("scope", values[currentIndex])
            }
            Kirigami.SearchField {
                objectName: "textFilter"
                width: Kirigami.Units.gridUnit * 10
                placeholderText: "Search"
                text: page.filters.text
                onTextChanged: if (text !== page.filters.text) page.setFilter("text", text)
            }
            QQC2.Button { objectName: "installButton"; text: "Install..."; icon.name: "download"; enabled: app.extensionsSupported; onClicked: install.open() }
            QQC2.Button { objectName: "marketplacesButton"; text: "Marketplaces..."; icon.name: "applications-internet"; enabled: app.extensionsSupported; onClicked: marketplaces.open() }
            QQC2.ToolButton { icon.name: "view-refresh"; text: "Refresh"; display: QQC2.AbstractButton.IconOnly; onClicked: app.refreshExtensions(); QQC2.ToolTip.text: text; QQC2.ToolTip.visible: hovered }
        }
        Kirigami.InlineMessage {
            objectName: "changeNote"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: page.changeNote !== ""
            type: Kirigami.MessageType.Positive
            text: app.plainText(page.changeNote)
            showCloseButton: true
            onVisibleChanged: if (!visible) page.changeNote = ""
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            visible: app.loadErrors.extensions !== undefined
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load skills and plugins: " + app.loadErrors.extensions)
            actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshExtensions() }
        }
        Kirigami.Separator { Layout.fillWidth: true }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Kirigami.PlaceholderMessage {
                objectName: "unsupportedMessage"
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: !app.extensionsSupported
                icon.name: "dialog-information"
                text: "This Switchyard Core does not manage skills and plugins"
                explanation: "Update Switchyard Core to list, turn on or off, install and remove skills and plugins here."
            }
            Kirigami.PlaceholderMessage {
                objectName: "loadingMessage"
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: app.extensionsSupported && !app.extensionsLoaded && app.loadErrors.extensions === undefined
                icon.name: "view-refresh"
                text: "Loading skills and plugins"
                explanation: "Core asks the claude and codex programs for them, which can take a while. The rest of Switchyard is ready meanwhile."
            }
            Kirigami.PlaceholderMessage {
                objectName: "emptyMessage"
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: app.extensionsSupported && app.extensionsLoaded && page.shown.length === 0 && app.loadErrors.extensions === undefined
                icon.name: "puzzle"
                text: app.plainText(app.extensions.length === 0 ? "No skills or plugins yet" : "Nothing matches the filters")
                explanation: app.plainText(app.extensions.length === 0 ? "Install a plugin from a marketplace to get started." : "")
                helpfulAction: app.extensions.length === 0
                    ? installAction : resetAction
                Kirigami.Action { id: installAction; text: "Install a plugin"; icon.name: "download"; onTriggered: install.open() }
                Kirigami.Action { id: resetAction; text: "Clear filters"; icon.name: "edit-clear-all"; onTriggered: page.reset() }
            }

            RowLayout {
                anchors.fill: parent
                visible: app.extensionsSupported && page.shown.length > 0
                spacing: 0
                ListView {
                    id: list
                    objectName: "extensionList"
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 20
                    Layout.fillHeight: true
                    clip: true
                    model: page.shown
                    delegate: QQC2.ItemDelegate {
                        id: row
                        required property var modelData
                        width: ListView.view.width
                        highlighted: page.selectedId === modelData.id
                        onClicked: page.selectedId = modelData.id
                        font: Kirigami.Theme.defaultFont
                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing
                            Kirigami.Icon { source: row.modelData.kind === "plugin" ? "plugins" : "tools-wizard"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                            ColumnLayout {
                                spacing: 0
                                Layout.fillWidth: true
                                QQC2.Label { textFormat: Text.PlainText; text: row.modelData.name; elide: Text.ElideRight; Layout.fillWidth: true; font.bold: row.modelData.enabled }
                                QQC2.Label {
                                    textFormat: Text.PlainText
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    opacity: 0.7
                                    font: Kirigami.Theme.smallFont
                                    text: (row.modelData.agent === "codex" ? "Codex" : "Claude") + " - " + row.modelData.kind + " - " + row.modelData.scope
                                          + (row.modelData.enabled ? "" : " - off")
                                }
                            }
                            Kirigami.Icon {
                                visible: row.modelData.runs_code && row.modelData.runs_code.length > 0
                                source: "dialog-warning"
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: implicitWidth
                                // Kirigami.Icon draws through its own scene graph node that was painted above the dimmed
                                // overlay, through the confirmation dialog. Rendering it into a layer makes it an ordinary item.
                                layer.enabled: true
                                QQC2.ToolTip.text: "Runs code outside the agent's sandbox"
                                QQC2.ToolTip.visible: hover.hovered
                                HoverHandler { id: hover }
                            }
                        }
                    }
                }
                Kirigami.Separator { Layout.fillHeight: true }
                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ExtensionDetail {
                        objectName: "extensionDetail"
                        anchors.fill: parent
                        visible: page.selected !== null
                        ext: page.selected
                        onChangeRequested: (action, e) => page.change(action, e)
                        onSelectRequested: (id) => page.selectedId = id
                    }
                    Kirigami.PlaceholderMessage {
                        anchors.centerIn: parent
                        visible: page.selected === null
                        text: "Pick a skill or plugin"
                        explanation: "Its description, files and actions show here."
                    }
                }
            }
        }
        }
        ToolFilesPane { }
        }
    }

    ExtensionConfirmDialog { id: confirm; onConfirmed: (action, ext) => page.perform(action, ext) }
    MarketplacesDialog { id: marketplaces }
    InstallPluginDialog { id: install; onInstallRequested: (plugin) => page.change("install", plugin) }
}
