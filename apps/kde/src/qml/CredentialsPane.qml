import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Credentials every agent can use. A binding says where a secret is; it is never shown here.
SettingsPane {
    id: pane
    title: "Credentials"
    heading: "Credentials"
    sub: "Every agent can use these, in addition to your normal terminal environment and logins."
    property bool isNew: false
    property string note: ""
    /// The stored kind of the entry being edited: one this app does not offer stays as it is.
    property string keptKind: ""
    readonly property var kindLabels: ({ kwallet: "KDE Wallet", secret_service: "Secret Service", aws_secrets_manager: "AWS Secrets Manager",
        one_password: "1Password", aws_role: "AWS role", keychain: "Keychain", env: "Environment variable" })
    readonly property var offered: ["kwallet", "secret_service", "aws_secrets_manager", "one_password", "aws_role"]
    readonly property var kinds: keptKind !== "" && offered.indexOf(keptKind) < 0 ? offered.concat(keptKind) : offered
    readonly property string kindValue: kinds[kind.currentIndex] || "kwallet"
    readonly property bool keyStore: kindValue === "kwallet" || kindValue === "secret_service" || kindValue === "keychain"
    readonly property bool takesValue: keyStore || kindValue === "aws_secrets_manager"
    readonly property bool usesAws: kindValue === "aws_secrets_manager" || kindValue === "aws_role"
    function label(value) { return kindLabels[value] || value }

    function select(b) {
        isNew = false; note = ""
        keptKind = b.kind
        kind.currentIndex = Math.max(0, kinds.indexOf(b.kind))
        name.text = b.name; reference.text = b.reference; secretField.wipe()
        ttl.value = b.ttl_seconds || 900
        envVar.text = b.env_var || ""; awsProfile.text = b.aws_source_profile || ""; awsRegion.text = b.aws_region || ""
        editor.open()
    }
    function startNew() { select({ name: "", kind: "kwallet", reference: "", ttl_seconds: 900 }); isNew = true }
    function save() {
        const id = name.text.trim()
        if (id === "") { editor.error = "Give the credential a name"; return }
        if (kindValue !== "aws_role" && envVar.text.trim() === "" && !id.startsWith("git:")) { editor.error = "Name the environment variable the agents get it in"; return }
        const b = { name: id, kind: kindValue, reference: reference.text.trim() || (keyStore ? id : ""), ttl_seconds: ttl.value }
        if (kindValue !== "aws_role" && envVar.text.trim() !== "") b.env_var = envVar.text.trim()
        if (usesAws && awsProfile.text.trim() !== "") b.aws_source_profile = awsProfile.text.trim()
        if (usesAws && awsRegion.text.trim() !== "") b.aws_region = awsRegion.text.trim()
        const request = { binding: b }
        // Line breaks at the ends come with a paste; nothing inside changes.
        const value = secretField.input.text.replace(/^[\r\n]+|[\r\n]+$/g, "")
        if (takesValue && value !== "") request.secret = value
        editor.busy = true
        editor.error = ""
        app.call("credentials.save", request, function(ok, r, m) {
            editor.busy = false
            if (!ok) { editor.error = m; return }
            pane.note = "Saved. Agents get it when they are started or resumed."
            editor.close()
        })
    }
    onVisibleChanged: if (!visible) secretField.wipe()
    actions: ActionButton { objectName: "credentialNew"; kind: "primary"; icon.name: "list-add"; text: "Add credential"; onClicked: pane.startNew() }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.credentials !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load credentials: " + app.loadErrors.credentials)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    Words { objectName: "credentialSaved"; visible: text !== ""; text: pane.note; color: Look.toneInk("good"); wrapMode: Text.Wrap; Layout.fillWidth: true }
    Card {
        visible: app.credentials.length > 0
        Repeater {
            model: app.credentials
            delegate: ColumnLayout {
                id: entry
                required property var modelData
                required property int index
                Layout.fillWidth: true
                spacing: 0
                Rectangle { visible: entry.index > 0; Layout.fillWidth: true; Layout.leftMargin: Look.l; Layout.rightMargin: Look.l; implicitHeight: 1; color: Look.line }
                SettingRow {
                    label: entry.modelData.name
                    hint: entry.modelData.env_var || ""
                    iconName: "lock"
                    Pill { objectName: "credentialStore-" + entry.modelData.name; text: pane.label(entry.modelData.kind) }
                    ActionButton { objectName: "credentialEdit-" + entry.modelData.name; text: "Edit"; Accessible.name: "Edit " + entry.modelData.name; onClicked: pane.select(entry.modelData) }
                    ActionButton { objectName: "credentialDelete-" + entry.modelData.name; kind: "danger"; icon.name: "edit-delete"; tip: "Delete " + entry.modelData.name; onClicked: confirmDelete.ask(entry.modelData) }
                }
            }
        }
    }
    EmptyNote { visible: app.credentials.length === 0 && app.loadErrors.credentials === undefined; Layout.fillWidth: true; title: "No credentials yet." }
    ConnectorCard { service: "onepassword" }

    // What is typed goes away with the dialog.
    SyDialog {
        id: editor
        objectName: "credentialDialog"
        title: pane.isNew ? "Add credential" : "Edit credential"
        preferredWidth: Look.size(520)
        property string error: ""
        property bool busy: false
        property string openedAs: ""
        readonly property string typed: [name.text, kind.currentIndex, envVar.text, secretField.input.text, reference.text, awsProfile.text, awsRegion.text, ttl.value].join("\n")
        readonly property bool dirty: opened && typed !== openedAs
        onDirtyChanged: app.setUnsavedSettings("The credential you are editing", dirty)
        onOpened: { error = ""; busy = false; openedAs = typed; (pane.isNew ? name : envVar).forceActiveFocus() }
        onClosed: secretField.wipe()
        ColumnLayout {
            spacing: Look.m
            Labeled {
                label: "Name"
                EntryField { id: name; objectName: "credentialName"; Layout.fillWidth: true; readOnly: !pane.isNew; Accessible.name: "Name" }
            }
            Labeled {
                label: "Stored in"
                Dropdown { id: kind; objectName: "credentialKind"; Layout.fillWidth: true; model: pane.kinds.map(k => pane.label(k)); Accessible.name: "Stored in" }
            }
            Labeled {
                label: "Environment variable"
                visible: pane.kindValue !== "aws_role"
                EntryField { id: envVar; objectName: "credentialEnvVar"; Layout.fillWidth: true; mono: true; Accessible.name: "Environment variable" }
            }
            FormField {
                id: secretField
                name: "value"; label: "Value"; inputName: "credentialValue"; revealName: "credentialReveal"; what: "value"
                secret: true
                visible: pane.takesValue
                hint: "Leave empty to use a secret that is already there."
                onEdited: (text) => value = text
                function wipe() { value = ""; input.text = ""; revealed = false }
            }
            Labeled {
                label: "Reference"
                EntryField {
                    id: reference
                    objectName: "credentialReference"
                    Layout.fillWidth: true
                    mono: true
                    Accessible.name: "Reference"
                    placeholderText: pane.keyStore ? "Item name (empty: the credential's name)"
                        : pane.kindValue === "aws_secrets_manager" ? "Secret name or ARN; name#key picks one key of a JSON secret"
                        : pane.kindValue === "one_password" ? "op://vault/item/field" : pane.kindValue === "aws_role" ? "Role ARN" : ""
                }
            }
            Labeled {
                label: "AWS profile"
                visible: pane.usesAws
                EntryField { id: awsProfile; objectName: "credentialAwsProfile"; Layout.fillWidth: true; mono: true; Accessible.name: "AWS profile" }
            }
            Labeled {
                label: "AWS region"
                visible: pane.usesAws
                EntryField { id: awsRegion; objectName: "credentialAwsRegion"; Layout.fillWidth: true; mono: true; Accessible.name: "AWS region" }
            }
            Labeled {
                label: "Lifetime (seconds)"
                visible: pane.kindValue === "aws_role"
                QQC2.SpinBox { id: ttl; from: 60; to: 86400; stepSize: 60; editable: true; Accessible.name: "Lifetime in seconds" }
            }
            Words { objectName: "credentialError"; visible: text !== ""; text: editor.error; color: Look.toneInk("bad"); wrapMode: Text.Wrap; Layout.fillWidth: true }
        }
        footer: DialogButtons {
            objectName: "credentialsButtons"
            acceptText: "Save"
            busy: editor.busy
            onRejected: editor.close()
            onAccepted: pane.save()
        }
    }

    SyDialog {
        id: confirmDelete
        objectName: "credentialDeleteDialog"
        title: "Delete credential"
        property var binding: ({})
        property string error: ""
        function ask(b) { binding = b; error = ""; open() }
        ColumnLayout {
            spacing: Look.l
            Words { text: "Delete \"" + (confirmDelete.binding.name || "") + "\"?"; font.weight: Font.DemiBold; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Words { objectName: "credentialDeleteMessage"; text: "Agents no longer get it. The value stays in " + pane.label(confirmDelete.binding.kind || "") + "."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: confirmDelete.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(confirmDelete.error) }
            DialogButtons {
                objectName: "credentialDeleteButtons"
                acceptText: "Delete"
                destructive: true
                onRejected: confirmDelete.close()
                onAccepted: app.call("credentials.delete", { name: confirmDelete.binding.name }, function(ok, r, m) {
                    if (!ok) { confirmDelete.error = m; return }
                    confirmDelete.close()
                })
            }
        }
    }
}
