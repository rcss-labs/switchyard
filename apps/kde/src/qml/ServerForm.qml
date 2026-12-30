import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts

/// A server to add or change. What is typed here goes to Core by form.ctl.save and is kept nowhere; a password that
/// is stored is never read back, only replaced or forgotten.
SyDialog {
    id: form
    objectName: "serverForm"
    /// Whose list it is: the agent's (`app.servers`) or the one of Settings (`app.connections`).
    property var ctl: app.servers
    property var view: ({})
    /// The agent runs on another computer: a key file is a file there.
    property bool onHost: false

    property string serverId: ""
    property string protocol: "ssh"
    property string auth: "password"
    /// What Core has: a password is stored for this way of signing in.
    property bool stored: false
    property string storedAuth: ""
    property bool replacing: false
    property bool forgetting: false
    property bool busy: false
    /// The number of the save this form waits for: an answer to any other one is not its own.
    property int pending: 0
    /// What was refused, by field.
    property var errors: ({})

    readonly property bool rdp: protocol === "rdp"
    readonly property bool takesSecret: auth === "password" || auth === "key_file"
    readonly property bool showSaved: stored && auth === storedAuth && !replacing
    readonly property bool tries: view.usable === true
    readonly property string store: view.secretStore || "the key store"

    preferredWidth: Look.size(560)
    title: serverId === "" ? "Add server" : "Edit server"

    function load(row) {
        serverId = row.id || ""
        protocol = row.protocol || "ssh"
        auth = row.auth || "password"
        stored = row.hasSecret === true
        storedAuth = row.auth || ""
        replacing = false
        forgetting = false
        busy = false
        pending = 0
        errors = ({})
        buttons.error = ""
        nameField.text = row.id ? app.plainText(row.name) : ""
        address.text = row.address || ""
        port.text = row.port ? String(row.port) : ""
        user.text = row.user || ""
        keyFile.text = row.keyFile || ""
        secret.clear()
        protocols.currentIndex = (view.protocols || []).indexOf(protocol)
        open()
    }
    function add() { load({}) }
    function edit(row) { load(row) }
    function pick(next) {
        if (next === auth) return
        auth = next
        secret.clear()
        forgetting = false
        errors = ({})
    }
    function pickProtocol(next) {
        if (next === protocol) return
        protocol = next
        if (next === "rdp" && auth === "key_file") pick("password")
        errors = ({})
    }
    function send() {
        if (busy) return
        busy = true
        errors = ({})
        buttons.error = ""
        pending = form.ctl.newSave()
        form.ctl.save(pending, { id: serverId, name: nameField.text, protocol: protocol, address: address.text, port: port.text, user: user.text, auth: auth, keyFile: keyFile.text },
                         takesSecret && !showSaved ? secret.text : "", forgetting, tries)
    }
    onClosed: { secret.clear(); busy = false; pending = 0 }

    property Connections answers: Connections {
        target: form.ctl
        enabled: form.busy
        function onSaved(number) { if (number === form.pending) form.close() }
        function onRefused(number, field, message) {
            if (number !== form.pending) return
            form.busy = false
            const shown = ({ name: true, protocol: true, auth: true, address: true, port: true, user: true, keyFile: form.auth === "key_file", secret: form.takesSecret })
            if (!shown[field]) {
                buttons.error = app.plainText(message)
                return
            }
            form.errors = ({ [field]: message })
            form.refusedRow = ({ name: nameRow, protocol: protocolRow, auth: authRow, address: addressRow, port: portRow, user: userRow, keyFile: keyFileRow, secret: secretRow })[field]
            const input = ({ name: nameField, protocol: protocols, auth: authChoice, address: address, port: port, user: user, keyFile: keyFile, secret: secret })[field]
            if (input.visible) input.forceActiveFocus(Qt.OtherFocusReason)
            revealLater.restart()
        }
    }

    // A refused field and what is said under it are brought into sight, once it is laid out.
    property Item refusedRow: null
    property Timer revealLater: Timer {
        interval: 50
        onTriggered: {
            const flick = form.flickable
            const top = form.refusedRow.mapToItem(flick.contentItem, 0, 0).y
            const bottom = top + form.refusedRow.height + Look.xs
            if (top < flick.contentY) flick.contentY = Math.max(0, top - Look.xs)
            else if (bottom > flick.contentY + flick.height) flick.contentY = bottom - flick.height
        }
    }

    component Field: ColumnLayout {
        id: field
        property string name
        property string label
        property string hint
        property string hintName
        property string error
        default property alias content: holder.data
        Layout.fillWidth: true
        spacing: Look.xs
        Words { visible: text !== ""; text: field.label; font.weight: Font.DemiBold }
        RowLayout { id: holder; Layout.fillWidth: true; spacing: Look.s }
        Words { visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; small: true; text: field.hint; objectName: field.hintName }
        Words {
            objectName: "serverError-" + field.name
            visible: field.error !== ""
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            color: Look.toneInk("bad")
            text: field.error === "" ? "" : "\u25b2 " + field.error
            Accessible.role: Accessible.AlertMessage
            Accessible.name: field.error
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Look.m
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.m
            Field {
                id: nameRow
                Layout.alignment: Qt.AlignTop
                name: "name"
                label: "Name"
                hint: "The agent uses this name."
                error: form.errors.name || ""
                EntryField { id: nameField; objectName: "serverFormName"; Layout.fillWidth: true; maximumLength: 40; Accessible.name: "Name"; Accessible.description: form.errors.name || "" }
            }
            Field {
                id: protocolRow
                Layout.alignment: Qt.AlignTop
                Layout.fillWidth: false
                // A long refusal wraps under the list instead of widening its column.
                Layout.maximumWidth: protocols.implicitWidth
                name: "protocol"
                label: "Protocol"
                error: form.errors.protocol || ""
                Dropdown {
                    id: protocols
                    objectName: "serverFormProtocol"
                    // Only what this Core can do is offered.
                    model: (form.view.protocols || []).map((word) => word.toUpperCase())
                    Accessible.name: "Protocol"
                    onActivated: (index) => form.pickProtocol(form.view.protocols[index])
                }
            }
        }
        Field {
            id: addressRow
            name: "address"
            label: "Address"
            hint: form.rdp ? "A host name or an IP address." : "A host name, an IP address, or a Host of your SSH configuration."
            error: form.errors.address || ""
            EntryField { id: address; objectName: "serverFormAddress"; Layout.fillWidth: true; mono: true; inputMethodHints: Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText; Accessible.name: "Address"; Accessible.description: form.errors.address || "" }
        }
        Field {
            id: portRow
            name: "port"
            label: "Port"
            error: form.errors.port || ""
            EntryField { id: port; objectName: "serverFormPort"; Layout.preferredWidth: Look.size(120); inputMethodHints: Qt.ImhDigitsOnly; Accessible.name: "Port"; Accessible.description: form.errors.port || "" }
            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; small: true; text: form.rdp ? "Empty: 3389" : "Empty: 22, or what your SSH configuration says." }
        }
        Field {
            id: userRow
            name: "user"
            label: "User name"
            hint: form.rdp ? "May be DOMAIN\\name." : "Empty: what your SSH configuration says, else your own."
            error: form.errors.user || ""
            EntryField { id: user; objectName: "serverFormUser"; Layout.fillWidth: true; mono: true; inputMethodHints: Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText; Accessible.name: "User name"; Accessible.description: form.errors.user || "" }
        }
        Field {
            id: authRow
            name: "auth"
            label: "Sign in with"
            error: form.errors.auth || ""
            hint: form.auth !== "own" ? ""
                  : form.rdp ? "The RDP program asks for the password itself when you open the desktop."
                  : "The agent's computer logs in as ssh does in a terminal there: your configuration and ssh-agent."
            Segments {
                id: authChoice
                options: form.rdp ? [{ id: "password", label: "Password" }, { id: "own", label: "The RDP program asks" }]
                                  : [{ id: "password", label: "Password" }, { id: "key_file", label: "Key file" }, { id: "own", label: "My own SSH setup" }]
                current: form.auth
                prefix: "serverAuth-"
                onPicked: (id) => form.pick(id)
            }
        }
        Field {
            id: keyFileRow
            visible: form.auth === "key_file"
            name: "keyFile"
            label: "Key file"
            hintName: "serverFormKeyThere"
            hint: form.onHost ? "The file is on " + (form.view.computer || "") + ", where this agent runs." : ""
            error: form.errors.keyFile || ""
            EntryField { id: keyFile; objectName: "serverFormKeyFile"; Layout.fillWidth: true; mono: true; placeholderText: "~/.ssh/id_ed25519"; Accessible.name: "Key file"; Accessible.description: form.errors.keyFile || "" }
            ActionButton {
                objectName: "serverFormKeyChoose"
                visible: !form.onHost
                text: "Choose\u2026"
                Accessible.name: "Choose the key file"
                onClicked: chooser.open()
            }
        }
        Field {
            id: secretRow
            visible: form.takesSecret
            name: "secret"
            label: form.auth === "key_file" ? "Passphrase" : "Password"
            readonly property bool replacing: form.replacing && form.stored && form.auth === form.storedAuth
            hintName: replacing ? "serverSecretStays" : ""
            hint: replacing ? "Left empty, the saved " + (form.auth === "key_file" ? "passphrase" : "password") + " stays."
                  : (form.auth === "key_file" ? "Empty when the key has none, or your ssh-agent holds it. " : "")
                    + "Kept in " + form.store + ". The agent is not shown it."
            error: form.errors.secret || ""
            EntryField {
                id: secret
                objectName: "serverFormSecret"
                visible: !form.showSaved
                Layout.fillWidth: true
                echoMode: TextInput.Password
                passwordMaskDelay: 0
                inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                Accessible.name: form.auth === "key_file" ? "Passphrase" : "Password"
                Accessible.description: form.errors.secret || ""
            }
            ActionButton {
                objectName: "serverSecretKeep"
                visible: secretRow.replacing
                text: "Keep the saved one"
                onClicked: { secret.clear(); form.replacing = false }
            }
            Words {
                objectName: "serverSecretSaved"
                visible: form.showSaved
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: form.forgetting ? "Forgotten when you save." : "Saved"
            }
            ActionButton {
                objectName: "serverSecretReplace"
                visible: form.showSaved && !form.forgetting
                text: "Replace"
                Accessible.name: form.auth === "key_file" ? "Replace the passphrase" : "Replace the password"
                onClicked: { form.replacing = true; secret.forceActiveFocus(Qt.TabFocusReason) }
            }
            ActionButton {
                objectName: "serverSecretForget"
                visible: form.showSaved
                text: form.forgetting ? "Keep" : "Forget"
                Accessible.name: (form.forgetting ? "Keep the " : "Forget the ") + (form.auth === "key_file" ? "passphrase" : "password")
                onClicked: form.forgetting = !form.forgetting
            }
        }
    }

    property FileDialog chooser: FileDialog {
        id: chooser
        title: "Choose the key file"
        onAccepted: keyFile.text = app.localPath(selectedFile)
    }

    footer: DialogButtons {
        id: buttons
        objectName: "serverFormButtons"
        acceptText: form.tries ? "Save and try" : "Save"
        busy: form.busy
        onRejected: form.close()
        onAccepted: form.send()
    }
}
