import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Credentials every agent can use. A binding says where a secret is; it is never shown here.
SettingsPane {
    id: pane
    title: "Credentials"
    property bool isNew: false
    property bool editing: false
    showSave: editing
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
        isNew = false; editing = true; message = ""
        keptKind = b.kind
        kind.currentIndex = Math.max(0, kinds.indexOf(b.kind))
        name.text = b.name; reference.text = b.reference; secret.text = ""
        ttl.value = b.ttl_seconds || 900
        envVar.text = b.env_var || ""; awsProfile.text = b.aws_source_profile || ""; awsRegion.text = b.aws_region || ""
    }
    function startNew() { select({ name: "", kind: "kwallet", reference: "", ttl_seconds: 900 }); isNew = true }
    function close() { editing = false; secret.text = ""; message = "" }
    onVisibleChanged: if (!visible) secret.text = ""
    onSaveRequested: {
        const id = name.text.trim()
        if (id === "") { report(false, "Give the credential a name"); return }
        if (kindValue !== "aws_role" && envVar.text.trim() === "" && !id.startsWith("git:")) { report(false, "Name the environment variable the agents get it in"); return }
        const b = { name: id, kind: kindValue, reference: reference.text.trim() || (keyStore ? id : ""), ttl_seconds: ttl.value }
        if (kindValue !== "aws_role" && envVar.text.trim() !== "") b.env_var = envVar.text.trim()
        if (usesAws && awsProfile.text.trim() !== "") b.aws_source_profile = awsProfile.text.trim()
        if (usesAws && awsRegion.text.trim() !== "") b.aws_region = awsRegion.text.trim()
        const request = { binding: b }
        if (takesValue && secret.text !== "") request.secret = secret.text
        saving = true
        message = ""
        app.call("credentials.save", request, function(ok, r, m) {
            report(ok, ok ? "Saved. Agents get it when they are started or resumed." : m)
            if (ok) { secret.text = ""; pane.isNew = false; reference.text = b.reference }
        })
    }

    QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        text: "Every agent can use these, in addition to your normal terminal environment and logins."
    }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.credentials !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load credentials: " + app.loadErrors.credentials)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    Repeater {
        model: app.credentials
        RowLayout {
            required property var modelData
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; text: modelData.name; font.bold: true; elide: Text.ElideRight; Layout.preferredWidth: Kirigami.Units.gridUnit * 12 }
            QQC2.Label { objectName: "credentialStore-" + modelData.name; textFormat: Text.PlainText; text: pane.label(modelData.kind); Layout.preferredWidth: Kirigami.Units.gridUnit * 10 }
            QQC2.Label { textFormat: Text.PlainText; text: modelData.env_var || ""; font.family: "monospace"; elide: Text.ElideRight; Layout.fillWidth: true }
            QQC2.Button { objectName: "credentialEdit-" + modelData.name; text: "Edit..."; icon.name: "document-edit"; onClicked: pane.select(modelData) }
            QQC2.Button { objectName: "credentialDelete-" + modelData.name; text: "Delete..."; icon.name: "edit-delete"; onClicked: confirmDelete.ask(modelData) }
        }
    }
    QQC2.Label { visible: app.credentials.length === 0 && app.loadErrors.credentials === undefined; text: "No credentials yet."; opacity: 0.75 }
    QQC2.Button { objectName: "credentialNew"; text: "Add credential..."; icon.name: "list-add"; onClicked: pane.startNew() }

    Kirigami.FormLayout {
        visible: pane.editing
        Layout.fillWidth: true
        QQC2.TextField { id: name; objectName: "credentialName"; Kirigami.FormData.label: "Name:"; Layout.fillWidth: true; readOnly: !pane.isNew }
        QQC2.ComboBox { id: kind; objectName: "credentialKind"; Kirigami.FormData.label: "Stored in:"; model: pane.kinds.map(k => pane.label(k)) }
        QQC2.TextField { id: envVar; objectName: "credentialEnvVar"; Kirigami.FormData.label: "Environment variable:"; visible: pane.kindValue !== "aws_role"; Layout.fillWidth: true; font.family: "monospace" }
        QQC2.TextField {
            id: secret
            objectName: "credentialValue"
            Kirigami.FormData.label: "Value:"
            visible: pane.takesValue
            Layout.fillWidth: true
            echoMode: TextInput.Password
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
        }
        QQC2.Label { visible: pane.takesValue; text: "Leave empty to use a secret that is already there."; opacity: 0.75; font: Kirigami.Theme.smallFont }
        QQC2.TextField {
            id: reference
            objectName: "credentialReference"
            Kirigami.FormData.label: "Reference:"
            Layout.fillWidth: true
            font.family: "monospace"
            placeholderText: pane.keyStore ? "Item name (empty: the credential's name)"
                : pane.kindValue === "aws_secrets_manager" ? "Secret name or ARN; name#key picks one key of a JSON secret"
                : pane.kindValue === "one_password" ? "op://vault/item/field" : pane.kindValue === "aws_role" ? "Role ARN" : ""
        }
        QQC2.TextField { id: awsProfile; objectName: "credentialAwsProfile"; Kirigami.FormData.label: "AWS profile:"; visible: pane.usesAws; font.family: "monospace" }
        QQC2.TextField { id: awsRegion; objectName: "credentialAwsRegion"; Kirigami.FormData.label: "AWS region:"; visible: pane.usesAws; font.family: "monospace" }
        QQC2.SpinBox { id: ttl; Kirigami.FormData.label: "Lifetime (seconds):"; visible: pane.kindValue === "aws_role"; from: 60; to: 86400; stepSize: 60; editable: true }
        QQC2.Button { text: "Cancel"; onClicked: pane.close() }
    }

    Kirigami.Heading { level: 4; text: "1Password" }
    ConnectorTokenRow { connector: "op-service-account"; label: "1Password service account token"; enabled: app.connectorsSupported }
    QQC2.Label { visible: !app.connectorsSupported; Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.75; text: "This version of Switchyard Core cannot store the service account token. Update Core to set it here." }

    SyDialog {
        id: confirmDelete
        objectName: "credentialDeleteDialog"
        title: "Delete credential"
        property var binding: ({})
        property string error: ""
        function ask(b) { binding = b; error = ""; open() }
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; text: "Delete \"" + (confirmDelete.binding.name || "") + "\"?"; font.bold: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
            QQC2.Label { objectName: "credentialDeleteMessage"; textFormat: Text.PlainText; text: "Agents no longer get it. The value stays in " + pane.label(confirmDelete.binding.kind || "") + "."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: confirmDelete.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(confirmDelete.error) }
            DialogButtons {
                objectName: "credentialDeleteButtons"
                acceptText: "Delete"
                destructive: true
                onRejected: confirmDelete.close()
                onAccepted: app.call("credentials.delete", { name: confirmDelete.binding.name }, function(ok, r, m) {
                    if (!ok) { confirmDelete.error = m; return }
                    if (name.text === confirmDelete.binding.name) pane.close()
                    confirmDelete.close()
                })
            }
        }
    }
}
