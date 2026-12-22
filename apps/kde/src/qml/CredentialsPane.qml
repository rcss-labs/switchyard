import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Credential bindings (admin). Bindings reference a secret; they never contain or show one.
SettingsPane {
    id: pane
    title: "Credentials"
    admin: true
    saveText: "Save binding"
    property bool isNew: false
    property bool editing: false
    readonly property var kinds: ["aws_role", "one_password", "keychain", "kwallet", "secret_service", "env"]
    readonly property var kindLabels: ["AWS role", "1Password", "Keychain", "KWallet", "Secret Service", "Environment variable"]

    function select(b) {
        isNew = false; editing = true; message = ""
        name.text = b.name; kind.currentIndex = Math.max(0, kinds.indexOf(b.kind)); reference.text = b.reference
        ttl.value = b.ttl_seconds || 900; visibility.currentIndex = b.visibility === "env_visible" ? 1 : 0
        envVar.text = b.env_var || ""; awsProfile.text = b.aws_source_profile || ""; awsRegion.text = b.aws_region || ""
    }
    function startNew() { select({ name: "", kind: "aws_role", reference: "", ttl_seconds: 900, visibility: "helper_only" }); isNew = true }
    onSaveRequested: {
        if (name.text.trim() === "") { report(false, "Give the binding a name"); return }
        const kindValue = kinds[kind.currentIndex]
        const b = { name: name.text.trim(), kind: kindValue, reference: reference.text.trim(), ttl_seconds: ttl.value,
                    visibility: kindValue === "env" ? "env_visible" : (visibility.currentIndex === 1 ? "env_visible" : "helper_only") }
        if (envVar.text.trim() !== "") b.env_var = envVar.text.trim()
        if (kindValue === "aws_role") { if (awsProfile.text.trim() !== "") b.aws_source_profile = awsProfile.text.trim(); if (awsRegion.text.trim() !== "") b.aws_region = awsRegion.text.trim() }
        saving = true
        app.call("credentials.save", { binding: b }, function(ok, r, m) { report(ok, ok ? "Saved" : m); if (ok) isNew = false })
    }

    QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.75; text: "A binding points at a secret (a role ARN, an op:// reference or an item name). Agents get short-lived credentials through helpers; the secret itself is never shown here." }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.credentials !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load credentials: " + app.loadErrors.credentials)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    RowLayout {
        Layout.fillWidth: true
        Repeater {
            model: app.credentials
            QQC2.ToolButton {
                required property var modelData
                text: app.plainText(modelData.name)
                checkable: true
                autoExclusive: true
                checked: pane.editing && !pane.isNew && name.text === modelData.name
                onClicked: pane.select(modelData)
            }
        }
        QQC2.ToolButton { text: "New binding"; icon.name: "list-add"; onClicked: pane.startNew() }
        Item { Layout.fillWidth: true }
    }
    QQC2.Label { textFormat: Text.PlainText; visible: !pane.editing; text: app.credentials.length === 0 ? "No credential bindings yet." : "Pick a binding to edit it."; opacity: 0.75 }

    Kirigami.FormLayout {
        visible: pane.editing
        Layout.fillWidth: true
        QQC2.TextField { id: name; Kirigami.FormData.label: "Name:"; Layout.fillWidth: true; readOnly: !pane.isNew }
        QQC2.ComboBox { id: kind; Kirigami.FormData.label: "Kind:"; model: pane.kindLabels }
        QQC2.TextField { id: reference; Kirigami.FormData.label: "Reference:"; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "Role ARN, op://vault/item/field or item name" }
        QQC2.SpinBox { id: ttl; Kirigami.FormData.label: "Lifetime (seconds):"; from: 60; to: 86400; stepSize: 60; editable: true }
        QQC2.ComboBox { id: visibility; Kirigami.FormData.label: "Visibility:"; model: ["Helper only (agent never sees the value)", "Environment visible (agent can read it)"]; enabled: pane.kinds[kind.currentIndex] !== "env" }
        QQC2.TextField { id: envVar; Kirigami.FormData.label: "Environment variable:"; visible: visibility.currentIndex === 1 || pane.kinds[kind.currentIndex] === "env"; font.family: "monospace" }
        QQC2.TextField { id: awsProfile; Kirigami.FormData.label: "AWS source profile:"; visible: pane.kinds[kind.currentIndex] === "aws_role"; font.family: "monospace" }
        QQC2.TextField { id: awsRegion; Kirigami.FormData.label: "AWS region:"; visible: pane.kinds[kind.currentIndex] === "aws_role"; font.family: "monospace" }
    }
    RowLayout {
        visible: pane.editing && !pane.isNew
        QQC2.Button { text: "Delete binding..."; icon.name: "edit-delete"; onClicked: confirmDelete.open() }
    }

    Kirigami.Heading { level: 4; text: "1Password" }
    ConnectorTokenRow { connector: "op-service-account"; label: "1Password service account token"; enabled: app.connectorsSupported }
    QQC2.Label { visible: !app.connectorsSupported; Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.75; text: "This version of Switchyard Core cannot store the service account token. Update Core to set it here." }

    SyDialog {
        id: confirmDelete
        title: "Delete binding"
        property string error: ""
        onOpened: error = ""
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; text: "Delete the credential binding \"" + name.text + "\"? Policies that list it lose access to it."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: confirmDelete.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(confirmDelete.error) }
            DialogButtons {
                acceptText: "Delete"
                destructive: true
                onRejected: confirmDelete.close()
                onAccepted: app.call("credentials.delete", { name: name.text }, function(ok, r, m) { if (ok) { confirmDelete.close(); pane.editing = false } else confirmDelete.error = m })
            }
        }
    }
}
