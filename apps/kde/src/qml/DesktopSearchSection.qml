import QtQuick
import QtQuick.Layouts

/// Settings, General: what the desktop's own search (KRunner) may show. A switch is stored at once, and only the key
/// `launcher` with it: the rest of the pane waits for Save.
Card {
    id: section
    objectName: "desktopSearchSection"
    title: "Desktop search"
    note: "Applies at once"
    /// Core said `launcher` among its capabilities.
    property bool supported: false
    /// What is on its way to Core; null when nothing is.
    property var sending: null
    property string error: ""
    visible: supported && app.settings.launcher !== undefined

    function ask() {
        supported = false
        if (app.connectionState !== "connected") return
        app.call("system.ping", {}, (ok, result) => { section.supported = ok && (result.capabilities || []).indexOf("launcher") >= 0 })
    }
    // Set rather than bound: a click would break the binding.
    function show() {
        const now = sending || app.settings.launcher || {}
        names.checked = now.agents !== false
        inbox.checked = names.checked && now.inbox === true
    }
    function save(agents, items) {
        sending = { agents: agents, inbox: agents && items } // with names off the search offers no Inbox items either
        error = ""
        show()
        app.saveSettings({ launcher: sending }, (ok, message) => {
            section.sending = null
            section.error = ok ? "" : app.plainText(message)
            section.show()
        })
    }
    Component.onCompleted: { ask(); show() }
    Connections {
        target: app
        function onConnectionStateChanged() { section.ask() }
        function onSettingsChanged() { section.show() }
    }

    SwitchRow {
        id: names
        switchName: "searchAgentsBox"
        enabled: section.sending === null
        label: "Find agents from the desktop's search"
        hintName: "searchAgentsNote"
        hint: "Their names, ticket keys, projects and branches show as you type. A name can be a ticket's title that somebody else wrote."
        onToggled: section.save(checked, inbox.checked)
    }
    SettingRow {
        label: "Also Inbox items"
        hintName: "searchInboxNote"
        hint: "Titles of tickets and messages from other people."
        Toggle {
            id: inbox
            objectName: "searchInboxBox"
            text: "Also Inbox items"
            enabled: names.checked && section.sending === null
            opacity: names.checked ? 1 : 0.45
            Accessible.name: text
            Accessible.description: "Titles of tickets and messages from other people."
            onToggled: section.save(names.checked, checked)
        }
    }
    Words {
        visible: section.error !== ""
        Layout.fillWidth: true
        Layout.margins: Look.l
        wrapMode: Text.Wrap
        color: Look.toneInk("bad")
        text: section.error
    }
    Words {
        objectName: "searchDesktopLine"
        text: "Switch the whole search off in: System Settings, Search, Plasma Search"
        quiet: true
        small: true
        Layout.fillWidth: true
        Layout.margins: Look.l
        Layout.topMargin: 0
        wrapMode: Text.Wrap
    }
}
