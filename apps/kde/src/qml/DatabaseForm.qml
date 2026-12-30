import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts

/// A database to add or change (docs/api.md, "Databases"). As in ServerForm, a password goes into one call and is kept
/// nowhere. The text of a chosen CA file goes into the same call and is never shown.
SyDialog {
    id: form
    objectName: "databaseForm"
    /// Whose list it is: the agent's (`app.servers`) or the one of Settings (`app.connections`).
    property var ctl: app.servers
    property var view: ({})

    property string serverId: ""
    property string kind: "postgres"
    property string auth: "password"
    property string mode: "public"
    property string through: ""
    /// The CA file chosen now; without one, `keptCa` says what Core keeps.
    property string caName: ""
    property string caText: ""
    property string keptCa: ""
    /// Why the file chosen last cannot be used: nothing is saved until another is, or another way.
    property string caError: ""
    property bool replacing: false
    property bool forgetting: false
    property bool howtoShown: false
    property bool busy: false
    property int pending: 0
    property var errors: ({})

    readonly property bool mongo: kind === "mongodb"
    readonly property bool aws: auth === "aws_sso"
    /// The saved password is still Core's after this save: not after another kind or way of signing in.
    readonly property bool stored: form.ctl.revision >= 0 && form.ctl.keepsSecret(serverId, kind, auth)
    readonly property bool showSaved: stored && !replacing
    readonly property bool caRefused: mode === "ca" && caError !== ""
    readonly property bool tries: view.usable === true
    readonly property string store: view.secretStore || "the key store"
    readonly property var kinds: (view.databaseProtocols || []).map((word) => ({ id: word, label: word === "mongodb" ? "MongoDB" : "Postgres" }))
    readonly property var ways: [{ id: "", label: "Directly" }].concat((view.sshServers || []).map((s) => ({ id: s.id, label: "through " + s.name })))
    readonly property var certificates: form.ctl.certificateWays(through, auth)
    readonly property string howto: (view.databaseHowto || {})[kind] || ""

    preferredWidth: Look.size(560)
    title: serverId === "" ? "Add database" : "Edit database"

    function load(row) {
        serverId = row.id || ""
        kind = row.protocol || (view.databaseProtocols || [])[0] || "postgres"
        auth = row.auth || "password"
        mode = row.tlsMode || "public"
        through = row.through || ""
        caName = ""
        caText = ""
        keptCa = row.ca || ""
        caError = ""
        replacing = false
        forgetting = false
        howtoShown = false
        busy = false
        pending = 0
        errors = ({})
        buttons.error = ""
        nameField.text = row.id ? app.plainText(row.name) : ""
        address.text = row.address || ""
        port.text = row.port ? String(row.port) : ""
        database.text = row.database || ""
        user.text = row.user || ""
        profile.text = row.awsProfile || ""
        region.text = row.awsRegion || ""
        seconds.text = row.id ? (row.seconds ? String(row.seconds) : "") : "30"
        rows.text = row.id ? (row.rowLimit ? String(row.rowLimit) : "") : "500"
        hide.text = row.hide || ""
        secret.clear()
        open()
    }
    function add() { load({}) }
    function edit(row) { load(row) }
    function pickKind(next) {
        if (next === kind) return
        kind = next
        secret.clear()
        forgetting = false
        if (mongo && aws) pickAuth("password")
        errors = ({})
    }
    function pickAuth(next) {
        if (next === auth) return
        auth = next
        if (aws && mode === "none") mode = "public"
        secret.clear()
        forgetting = false
        errors = ({})
    }
    function pickThrough(next) {
        through = next
        if (next === "" && mode === "none") mode = "public"
        errors = ({})
    }
    function send() {
        if (busy) return
        busy = true
        errors = ({})
        buttons.error = ""
        pending = form.ctl.newSave()
        form.ctl.saveDatabase(pending, { id: serverId, name: nameField.text, protocol: kind, address: address.text, port: port.text, database: database.text,
                                            user: user.text, auth: auth, through: through, mode: mode, caName: caName, caText: caText,
                                            profile: profile.text, region: region.text, seconds: seconds.text, rows: rows.text, hide: hide.text },
                                 !aws && !showSaved ? secret.text : "", forgetting, tries)
    }
    onClosed: { secret.clear(); caText = ""; busy = false; pending = 0 }

    function refuse(field, message) {
        const places = ({ name: [nameRow, nameField], protocol: [kindRow, kindList], address: [addressRow, address], port: [portRow, port],
                          database: [databaseRow, database], user: [userRow, user], auth: [authRow, authChoice],
                          secret: aws ? null : [secretRow, secret], aws: aws ? [awsRow, profile] : null,
                          through: [throughRow, throughList], tls: [tlsRow, tlsList], limits: [limitsRow, seconds], hide: [hideRow, hide] })
        const place = places[field]
        if (!place) {
            buttons.error = app.plainText(message)
            return
        }
        errors = ({ [field]: message })
        refusedRow = place[0]
        if (place[1].visible) place[1].forceActiveFocus(Qt.OtherFocusReason)
        revealLater.restart()
    }
    property Connections answers: Connections {
        target: form.ctl
        enabled: form.busy
        function onSaved(number) { if (number === form.pending) form.close() }
        function onRefused(number, field, message) {
            if (number !== form.pending) return
            form.busy = false
            form.refuse(field, message)
        }
    }

    // A refused field, or the text that was asked for, is brought into sight once it is laid out.
    property Item refusedRow: null
    property Timer revealLater: Timer {
        interval: 50
        onTriggered: {
            const flick = form.flickable
            const top = form.refusedRow.mapToItem(flick.contentItem, 0, 0).y
            const bottom = top + form.refusedRow.height + Look.xs
            if (top < flick.contentY) flick.contentY = Math.max(0, top - Look.xs)
            else if (bottom > flick.contentY + flick.height) flick.contentY = Math.min(bottom - flick.height, top - Look.xs)
        }
    }

    component Field: ServerForm.Field {}
    component Entry: EntryField { Layout.fillWidth: true; mono: true; inputMethodHints: Qt.ImhNoAutoUppercase | Qt.ImhNoPredictiveText }
    /// A list of {id, label}; `chosen` is the id shown, also after the list was read again.
    component Choice: Dropdown {
        id: choice
        property string chosen
        textRole: "label"
        function sync() { currentIndex = (model || []).findIndex((entry) => entry.id === chosen) }
        onChosenChanged: sync()
        onModelChanged: Qt.callLater(sync)
        Component.onCompleted: sync()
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
                name: "database-name"
                label: "Name"
                hintName: "databaseFormNameHint"
                hint: "The agent uses this name: yard query " + (nameField.text.trim() || "NAME")
                error: form.errors.name || ""
                Entry { id: nameField; objectName: "databaseFormName"; mono: false; maximumLength: 40; Accessible.name: "Name"; Accessible.description: form.errors.name || "" }
            }
            Field {
                id: kindRow
                Layout.alignment: Qt.AlignTop
                Layout.fillWidth: false
                Layout.maximumWidth: kindList.implicitWidth
                name: "database-kind"
                label: "Kind"
                error: form.errors.protocol || ""
                Choice {
                    id: kindList
                    objectName: "databaseFormKind"
                    implicitWidth: Look.size(160)
                    model: form.kinds
                    chosen: form.kind
                    Accessible.name: "Kind"
                    onActivated: (index) => form.pickKind(form.kinds[index].id)
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.m
            Field {
                id: addressRow
                Layout.alignment: Qt.AlignTop
                name: "database-address"
                label: "Address"
                error: form.errors.address || ""
                Entry { id: address; objectName: "databaseFormAddress"; Accessible.name: "Address"; Accessible.description: form.errors.address || "" }
            }
            Field {
                id: portRow
                Layout.alignment: Qt.AlignTop
                Layout.fillWidth: false
                Layout.maximumWidth: Look.size(120)
                name: "database-port"
                label: "Port"
                error: form.errors.port || ""
                Entry { id: port; objectName: "databaseFormPort"; implicitWidth: Look.size(120); placeholderText: form.mongo ? "27017" : "5432"; inputMethodHints: Qt.ImhDigitsOnly; Accessible.name: "Port"; Accessible.description: form.errors.port || "" }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.m
            Field {
                id: databaseRow
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: 1
                name: "database-database"
                label: "Database"
                error: form.errors.database || ""
                Entry { id: database; objectName: "databaseFormDatabase"; Accessible.name: "Database"; Accessible.description: form.errors.database || "" }
            }
            Field {
                id: userRow
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: 1
                name: "database-user"
                label: "User name"
                error: form.errors.user || ""
                Entry { id: user; objectName: "databaseFormUser"; Accessible.name: "User name"; Accessible.description: form.errors.user || "" }
            }
        }
        Field {
            id: authRow
            name: "database-auth"
            label: "Sign in with"
            error: form.errors.auth || ""
            Segments {
                id: authChoice
                options: form.ctl.signInWays(form.kind)
                current: form.auth
                prefix: "databaseAuth-"
                onPicked: (id) => form.pickAuth(id)
            }
        }
        Field {
            id: secretRow
            visible: !form.aws
            name: "database-secret"
            label: "Password"
            readonly property bool replacing: form.replacing && form.stored
            hintName: "databaseSecretHint"
            hint: replacing ? "Left empty, the saved password stays." : "Kept in " + form.store + ". The agent is not shown it."
            error: form.errors.secret || ""
            EntryField {
                id: secret
                objectName: "databaseFormSecret"
                visible: !form.showSaved
                Layout.fillWidth: true
                echoMode: TextInput.Password
                passwordMaskDelay: 0
                inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                Accessible.name: "Password"
                Accessible.description: form.errors.secret || ""
            }
            ActionButton {
                objectName: "databaseSecretKeep"
                visible: secretRow.replacing
                text: "Keep the saved one"
                onClicked: { secret.clear(); form.replacing = false }
            }
            Words {
                objectName: "databaseSecretSaved"
                visible: form.showSaved
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: form.forgetting ? "Forgotten when you save." : "Saved"
            }
            ActionButton {
                objectName: "databaseSecretReplace"
                visible: form.showSaved && !form.forgetting
                text: "Replace"
                Accessible.name: "Replace the password"
                onClicked: { form.replacing = true; secret.forceActiveFocus(Qt.TabFocusReason) }
            }
            ActionButton {
                objectName: "databaseSecretForget"
                visible: form.showSaved
                text: form.forgetting ? "Keep" : "Forget"
                Accessible.name: (form.forgetting ? "Keep the " : "Forget the ") + "password"
                onClicked: form.forgetting = !form.forgetting
            }
        }
        ColumnLayout {
            id: awsRow
            visible: form.aws
            Layout.fillWidth: true
            spacing: Look.xs
            RowLayout {
                Layout.fillWidth: true
                spacing: Look.m
                Field {
                    Layout.preferredWidth: 1
                    name: "database-profile"
                    label: "Profile"
                    Entry { id: profile; objectName: "databaseFormProfile"; Accessible.name: "Profile"; Accessible.description: form.errors.aws || "" }
                }
                Field {
                    Layout.preferredWidth: 1
                    name: "database-region"
                    label: "Region"
                    Entry { id: region; objectName: "databaseFormRegion"; Accessible.name: "Region"; Accessible.description: form.errors.aws || "" }
                }
            }
            Field { name: "database-aws"; error: form.errors.aws || "" }
        }
        Field {
            id: throughRow
            name: "database-through"
            label: "Reach it"
            error: form.errors.through || ""
            Choice {
                id: throughList
                objectName: "databaseFormThrough"
                Layout.fillWidth: true
                model: form.ways
                chosen: form.through
                Accessible.name: "Reach it"
                onActivated: (index) => form.pickThrough(form.ways[index].id)
            }
        }
        Field {
            id: tlsRow
            name: "database-tls"
            label: "Certificate"
            error: form.errors.tls || (form.caRefused ? form.caError : "")
            Choice {
                id: tlsList
                objectName: "databaseFormCertificate"
                Layout.fillWidth: true
                model: form.certificates
                chosen: form.mode
                Accessible.name: "Certificate"
                onActivated: (index) => { form.mode = form.certificates[index].id; form.caError = ""; form.errors = ({}) }
            }
        }
        RowLayout {
            visible: form.mode === "ca"
            Layout.fillWidth: true
            spacing: Look.s
            ActionButton {
                objectName: "databaseFormCaChoose"
                Layout.alignment: Qt.AlignTop
                text: "Choose\u2026"
                Accessible.name: "Choose the CA file"
                onClicked: chooser.open()
            }
            Words {
                objectName: "databaseFormCa"
                Layout.fillWidth: true
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                text: form.caName !== "" ? form.caName : form.keptCa
            }
        }
        Field {
            id: limitsRow
            name: "database-limits"
            label: "Limits"
            hint: "Use a replica if you have one."
            error: form.errors.limits || ""
            Entry { id: seconds; objectName: "databaseFormSeconds"; Layout.fillWidth: false; implicitWidth: Look.size(90); maximumLength: 6; validator: RegularExpressionValidator { regularExpression: /[0-9]*/ } inputMethodHints: Qt.ImhDigitsOnly; Accessible.name: "Limit in seconds" }
            Words { text: "seconds" }
            Entry { id: rows; objectName: "databaseFormRows"; Layout.fillWidth: false; Layout.leftMargin: Look.s; implicitWidth: Look.size(90); maximumLength: 6; validator: RegularExpressionValidator { regularExpression: /[0-9]*/ } inputMethodHints: Qt.ImhDigitsOnly; Accessible.name: "Limit in rows" }
            Words { Layout.fillWidth: true; text: "rows" }
        }
        Field {
            id: hideRow
            name: "database-hide"
            label: "Hide columns"
            hint: "Separated by commas. A query can rename a column, so this is no barrier."
            error: form.errors.hide || ""
            Entry { id: hide; objectName: "databaseFormHide"; Accessible.name: "Hide columns"; Accessible.description: form.errors.hide || "" }
        }
        // Core's words, as they are; Switchyard never runs them.
        ColumnLayout {
            id: howtoRow
            visible: form.howtoShown && form.howto !== ""
            Layout.fillWidth: true
            spacing: Look.xs
            TextEdit {
                id: howtoText
                objectName: "databaseHowtoText"
                Layout.fillWidth: true
                readOnly: true
                selectByMouse: true
                activeFocusOnTab: true
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.Wrap
                text: form.howto
                color: Look.ink
                selectionColor: Brand.signalOrange
                selectedTextColor: Brand.carbon
                font.family: "monospace"
                font.pixelSize: Look.size(13)
                font.underline: activeFocus
                Accessible.name: "How to make a login that can only read: " + text
            }
            ActionButton {
                objectName: "databaseHowtoCopy"
                Layout.alignment: Qt.AlignRight
                text: "Copy"
                Accessible.name: "Copy the text"
                onClicked: { howtoText.selectAll(); howtoText.copy(); howtoText.deselect() }
            }
        }
    }

    property FileDialog chooser: FileDialog {
        id: chooser
        title: "Choose the CA file"
        onAccepted: form.takeCa(app.localPath(selectedFile))
    }
    function takeCa(path) {
        if (!opened) return // the chooser was answered after the form was closed
        const file = form.ctl.readCa(path)
        errors = ({})
        caError = file.error || ""
        caName = file.name || ""
        caText = file.text || ""
        if (!file.error) return
        refusedRow = tlsRow
        revealLater.restart()
    }

    footer: DialogButtons {
        id: buttons
        objectName: "databaseFormButtons"
        acceptText: form.tries ? "Save and try" : "Save"
        busy: form.busy
        acceptEnabled: !form.caRefused
        onRejected: form.close()
        onAccepted: form.send()
        leading: ActionButton {
            objectName: "databaseHowto"
            visible: form.howto !== ""
            kind: "ghost"
            checked: form.howtoShown
            text: "How to make a login that can only read"
            onClicked: {
                form.howtoShown = !form.howtoShown
                if (!form.howtoShown) return
                form.refusedRow = howtoRow
                form.revealLater.restart()
            }
        }
    }
}
