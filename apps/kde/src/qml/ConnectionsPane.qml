import QtQuick
import QtQuick.Layouts

/// Settings, Connections: the servers and databases that routines choose from (docs/api.md "Routines"; app.connections).
/// The rows and the forms are those of an agent's servers.
SettingsPane {
    id: pane
    objectName: "connectionsPane"
    title: "Connections"
    heading: "Connections"
    sub: "Servers and databases that routines can be given. A password stays until the connection is deleted or its password is forgotten."
    readonly property var ctl: app.connections
    readonly property var view: ctl.revision >= 0 ? ctl.view : ({})

    /// The forms and questions are made when first asked for: an agent's panel has its own under the same names.
    function form(row) { forms.active = true; forms.item.server(row) }
    function database(row) { forms.active = true; forms.item.database(row) }
    function ask(row) { forms.active = true; forms.item.askRemove(row) }
    function askKey(row, fingerprint) { forms.active = true; forms.item.askChange(row, fingerprint) }

    actions: [
        ActionButton {
            objectName: "connectionAdd"
            visible: pane.view.loaded === true
            text: "Add server"
            icon.name: "list-add"
            onClicked: pane.form(null)
        },
        ActionButton {
            objectName: "connectionDatabaseAdd"
            visible: pane.view.loaded === true && (pane.view.databaseProtocols || []).length > 0
            text: "Add database"
            icon.name: "list-add"
            onClicked: pane.database(null)
        }
    ]

    Words { objectName: "connectionsError"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; color: Look.toneInk("bad"); text: pane.view.error || "" }
    Words { objectName: "connectionsNote"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; color: Look.toneInk("attention"); text: pane.view.note || "" }
    Words { visible: pane.view.loaded !== true && (pane.view.error || "") === ""; quiet: true; text: "Reading\u2026" }
    EmptyNote {
        objectName: "connectionsEmpty"
        visible: pane.view.loaded === true && pane.ctl.rows.count === 0
        Layout.fillWidth: true
        iconName: "network-server"
        title: "No connections"
        text: "Add a server or a database, and choose it in a routine."
    }
    Repeater {
        model: pane.ctl.rows
        ServerRow {
            ctl: pane.ctl
            Layout.fillWidth: true
            usable: pane.view.usable === true
            onEditAsked: row.isDatabase ? pane.database(row) : pane.form(row)
            onRemoveAsked: pane.ask(row)
            onChangeAsked: (fingerprint) => pane.askKey(row, fingerprint)
        }
    }

    Loader {
        id: forms
        active: false
        visible: false
        sourceComponent: Item {
            function server(row) { row ? serverForm.edit(row) : serverForm.add() }
            function database(row) { row ? databaseForm.edit(row) : databaseForm.add() }
            function askRemove(row) { questions.askRemove(row) }
            function askChange(row, fingerprint) { questions.askChange(row, fingerprint) }
            ServerForm { id: serverForm; ctl: pane.ctl; view: pane.view }
            DatabaseForm { id: databaseForm; ctl: pane.ctl; view: pane.view }
            ServerDialogs {
                id: questions
                ctl: pane.ctl
                prefix: "connection"
                gone: (server) => {
                    const used = app.routines.usedBy(server.id)
                    let words = server.hasSecret ? " Its " + (server.auth === "key_file" ? "passphrase" : "password") + " is deleted."
                                                 : " No routine can use it any more."
                    if (used.length > 0)
                        words += " Used by the " + (used.length === 1 ? "routine " : "routines ") + used.join(", ") + ": the next run needs you."
                    return words
                }
            }
        }
    }
}
