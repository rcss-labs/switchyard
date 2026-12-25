import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import QtQuick.Templates as T

/// Skills and plugins for Claude Code and Codex in one list (design 12.6).
Rectangle {
    id: page
    objectName: "skillsPage"
    color: Look.page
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

    // `shown` is a new list after every change. The rows are changed in place instead, so the list keeps its place.
    property var byId: ({})
    ListModel { id: rows }
    function follow() {
        const next = {}
        for (const e of shown) next[e.id] = e
        for (let i = rows.count - 1; i >= 0; --i) if (!next[rows.get(i).eid]) rows.remove(i)
        byId = next
        shown.forEach((e, i) => {
            if (i < rows.count && rows.get(i).eid === e.id) return
            for (let j = i + 1; j < rows.count; ++j) if (rows.get(j).eid === e.id) { rows.move(j, i, 1); return }
            rows.insert(i, { eid: e.id })
        })
    }
    onShownChanged: follow()
    Component.onCompleted: follow()
    onFiltersChanged: list.positionViewAtBeginning()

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
            if (action !== "remove") detail.load() // an update can change the files and nothing else
            page.changeError = ""
            page.changeNote = "Done. Agents that are running pick this up after they restart."
            if (action === "remove" && page.selectedId === ext.id) page.selectedId = ""
            app.refreshExtensions()
        })
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        PageHeader {
            objectName: "skillsHeader"
            title: "Skills & Plugins"
            sub: "What Claude Code and Codex can use"
            ActionButton { visible: page.tab !== "files"; kind: "ghost"; icon.name: "view-refresh"; tip: "Refresh"; onClicked: app.refreshExtensions() }
            Segments {
                objectName: "skillsTabs"
                prefix: ""
                Accessible.name: "Page"
                options: [{ id: "skillsTab", label: "Skills & Plugins" }, { id: "filesTab", label: "Global files" }]
                current: page.tab === "files" ? "filesTab" : "skillsTab"
                onPicked: (id) => page.showTab(id === "filesTab" ? "files" : "skills")
            }
        }
        // What Core could not read of the plugins, in plain words, above whichever tab is open.
        Kirigami.InlineMessage {
            objectName: "extensionWarnings"
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.m
            visible: app.extensionWarnings.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText(app.extensionWarnings.join("\n"))
        }
        Words {
            objectName: "thisComputerNote"
            visible: text !== ""
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.s
            text: app.thisComputerNote
            quiet: true
            small: true
            wrapMode: Text.Wrap
        }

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

        FilterBar {
            Dropdown {
                id: cliBox
                objectName: "cliFilter"
                Accessible.name: "CLI"
                implicitWidth: 150
                readonly property var values: ["", "claude", "codex"]
                model: ["All CLIs", "Claude Code", "Codex"]
                currentIndex: Math.max(0, values.indexOf(page.filters.cli))
                onActivated: page.setFilter("cli", values[currentIndex])
            }
            Dropdown {
                objectName: "kindFilter"
                Accessible.name: "Kind"
                readonly property var values: ["", "plugin", "skill"]
                model: ["Plugins and skills", "Plugins", "Skills"]
                currentIndex: Math.max(0, values.indexOf(page.filters.kind))
                onActivated: page.setFilter("kind", values[currentIndex])
            }
            Dropdown {
                objectName: "scopeFilter"
                Accessible.name: "Scope"
                implicitWidth: 160
                readonly property var values: ["", "user", "project", "local", "plugin", "builtin"]
                model: ["Any scope", "User", "Project", "Local", "From a plugin", "Built in"]
                currentIndex: Math.max(0, values.indexOf(page.filters.scope))
                onActivated: page.setFilter("scope", values[currentIndex])
            }
            SearchBox {
                objectName: "textFilter"
                implicitWidth: Look.size(220)
                placeholderText: "Search"
                Accessible.name: "Search skills and plugins"
                text: page.filters.text
                onTextChanged: if (text !== page.filters.text) page.setFilter("text", text)
            }
            ActionButton { objectName: "installButton"; text: "Install..."; icon.name: "download"; enabled: app.extensionsSupported; onClicked: install.open() }
            ActionButton { objectName: "marketplacesButton"; text: "Marketplaces..."; icon.name: "applications-internet"; enabled: app.extensionsSupported; onClicked: marketplaces.open() }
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
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            visible: app.loadErrors.extensions !== undefined
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load skills and plugins: " + app.loadErrors.extensions)
            actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshExtensions() }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            EmptyNote {
                objectName: "unsupportedMessage"
                anchors.centerIn: parent
                width: Math.min(560, parent.width - Look.xl * 2)
                visible: !app.extensionsSupported
                iconName: "dialog-information"
                title: "This Switchyard Core does not manage skills and plugins"
                text: "Update Switchyard Core to list, turn on or off, install and remove skills and plugins here."
            }
            EmptyNote {
                objectName: "loadingMessage"
                anchors.centerIn: parent
                width: Math.min(560, parent.width - Look.xl * 2)
                visible: app.extensionsSupported && !app.extensionsLoaded && app.loadErrors.extensions === undefined
                iconName: "view-refresh"
                title: "Loading skills and plugins"
                text: "Core asks the claude and codex programs for them, which can take a while. The rest of Switchyard is ready meanwhile."
            }
            EmptyNote {
                objectName: "emptyMessage"
                anchors.centerIn: parent
                width: Math.min(560, parent.width - Look.xl * 2)
                visible: app.extensionsSupported && app.extensionsLoaded && page.shown.length === 0 && app.loadErrors.extensions === undefined
                iconName: "puzzle"
                title: app.extensions.length === 0 ? "No skills or plugins yet" : "Nothing matches the filters"
                text: app.extensions.length === 0 ? "Install a plugin from a marketplace to get started." : ""
                ActionButton { visible: app.extensions.length === 0; kind: "primary"; text: "Install a plugin"; icon.name: "download"; onClicked: install.open() }
                ActionButton { visible: app.extensions.length > 0; text: "Clear filters"; icon.name: "edit-clear-all"; onClicked: page.reset() }
            }

            RowLayout {
                anchors.fill: parent
                visible: app.extensionsSupported && page.shown.length > 0
                spacing: 0
                ListView {
                    id: list
                    objectName: "extensionList"
                    Layout.preferredWidth: Math.max(Look.size(230), Math.min(Look.size(360), page.width * 0.34))
                    Layout.fillHeight: true
                    Layout.leftMargin: Look.m
                    clip: true
                    model: rows
                    topMargin: Look.m
                    bottomMargin: Look.m
                    spacing: Look.xs
                    boundsBehavior: Flickable.StopAtBounds
                    QQC2.ScrollBar.vertical: ThinBar {}
                    delegate: T.ItemDelegate {
                        id: row
                        required property string eid
                        readonly property var entry: page.byId[eid] || ({ name: "", agent: "", kind: "", scope: "", enabled: true })
                        readonly property bool on: page.selectedId === eid
                        width: ListView.view.width - Look.m
                        implicitHeight: implicitContentHeight + Look.s * 2
                        leftPadding: Look.m; rightPadding: Look.m; topPadding: Look.s; bottomPadding: Look.s
                        hoverEnabled: true
                        highlighted: on
                        onClicked: page.selectedId = eid
                        Accessible.role: Accessible.ListItem
                        Accessible.name: entry.name + ", " + entry.kind + (entry.enabled ? "" : ", off")
                        background: Rectangle { radius: Look.radius; color: row.on ? Look.pick : row.hovered ? Look.hover : "transparent"; border.width: row.visualFocus ? 2 : 0; border.color: Look.focus }
                        contentItem: RowLayout {
                            spacing: Look.m
                            Glyph { source: row.entry.kind === "plugin" ? "plugins" : "tools-wizard" }
                            ColumnLayout {
                                spacing: 0
                                Layout.fillWidth: true
                                Words { text: row.entry.name; Layout.fillWidth: true; font.weight: row.entry.enabled ? Font.DemiBold : Font.Normal }
                                Words {
                                    Layout.fillWidth: true
                                    quiet: true
                                    small: true
                                    text: (row.entry.agent === "codex" ? "Codex" : "Claude") + " \u00b7 " + row.entry.kind + " \u00b7 " + row.entry.scope
                                }
                            }
                            Pill { visible: !row.entry.enabled; text: "Off" }
                            Glyph {
                                visible: !!row.entry.runs_code && row.entry.runs_code.length > 0
                                source: "dialog-warning"
                                color: Look.toneInk("attention")
                                size: 16
                                // Kirigami.Icon draws through its own scene graph node that was painted above the dimmed
                                // overlay, through the confirmation dialog. Rendering it into a layer makes it an ordinary item.
                                layer.enabled: true
                                QQC2.ToolTip.text: "Runs code with your access"
                                QQC2.ToolTip.visible: hover.hovered
                                HoverHandler { id: hover }
                            }
                        }
                    }
                }
                Rectangle { Layout.fillHeight: true; implicitWidth: 1; color: Look.line }
                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    ExtensionDetail {
                        id: detail
                        objectName: "extensionDetail"
                        anchors.fill: parent
                        visible: page.selected !== null
                        ext: page.selected
                        onChangeRequested: (action, e) => page.change(action, e)
                        onSelectRequested: (id) => page.selectedId = id
                    }
                    EmptyNote {
                        anchors.centerIn: parent
                        width: parent.width - Look.xl * 2
                        visible: page.selected === null
                        title: "Pick a skill or plugin"
                        text: "Its description, files and actions show here."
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
