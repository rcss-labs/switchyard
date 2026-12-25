import QtQuick
import QtQuick.Layouts

/// The one form of all services. Everything typed goes away with it.
SyDialog {
    id: dialog
    objectName: "connectorForm"
    readonly property var form: app.connectors
    readonly property bool yumdrake: form.formService === "yumdrake"
    readonly property bool hasSite: form.formFields.indexOf("site") >= 0
    title: form.formService === "" ? "" : form.formTitle
    preferredWidth: Look.size(520)

    function fieldNamed(name) { return name === "site" ? site : name === "email" ? email : name === "agents_token" ? agents : token }
    function take() { const first = form.firstEmptyField(); (first === "" ? token : fieldNamed(first)).input.forceActiveFocus() }
    function sync() {
        if (form.formService !== "" && !opened) { token.revealed = false; agents.revealed = false; open() }
        else if (form.formService === "" && opened) close()
    }
    onOpened: Qt.callLater(take)
    onClosed: { token.revealed = false; agents.revealed = false; form.close() }
    Connections {
        target: app.connectors
        function onFormChanged() { dialog.sync() }
        // After the click or the key that sent the form is done with the keyboard.
        function onRefused(field) { Qt.callLater(() => dialog.fieldNamed(field).take()) }
    }
    Component.onCompleted: sync()

    ColumnLayout {
        spacing: Look.l
        FormField {
            id: site
            name: "site"
            label: dialog.yumdrake ? "Server" : "Site"
            placeholder: dialog.yumdrake ? "https://yumdrake.example.com" : "team.atlassian.net"
            visible: dialog.hasSite
            value: dialog.form.site
            readOnly: dialog.form.checking
            error: dialog.form.failedField === "site" ? dialog.form.failure : ""
            onEdited: (text) => dialog.form.site = text
            onLeftField: dialog.form.leaveSite()
            onSubmitted: dialog.form.submit()
        }
        FormField {
            id: email
            name: "email"; label: "Email"; placeholder: "you@example.com"
            visible: dialog.form.formFields.indexOf("email") >= 0
            value: dialog.form.email
            readOnly: dialog.form.checking
            error: dialog.form.failedField === "email" ? dialog.form.failure : ""
            onEdited: (text) => dialog.form.email = text
            onSubmitted: dialog.form.submit()
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Look.xs
            FormField {
                id: token
                name: "token"; label: dialog.yumdrake ? "Your token" : "Token"; placeholder: "Paste the token"
                secret: true
                value: dialog.form.token
                hint: dialog.form.tokenHint
                readOnly: dialog.form.checking
                error: dialog.form.failedField === "token" ? dialog.form.failure : ""
                onEdited: (text) => dialog.form.token = text
                onSubmitted: dialog.form.submit()
            }
            WebLink {
                objectName: "connectorTokenPage"
                visible: !dialog.yumdrake || dialog.form.tokenPageOffered
                text: dialog.form.tokenPageTitle
                onClicked: dialog.form.openTokenPage()
            }
            Words {
                objectName: "connectorPermissions"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: dialog.form.permissions
                quiet: true
            }
        }
        ColumnLayout {
            visible: dialog.yumdrake
            Layout.fillWidth: true
            spacing: Look.xs
            FormField {
                id: agents
                name: "agentsToken"; label: "Agents' token"; placeholder: "Paste the token"
                secret: true
                revealName: "connectorAgentsReveal"
                what: "agents' token"
                value: dialog.form.agentsToken
                hint: dialog.form.agentsTokenHint
                readOnly: dialog.form.checking
                error: dialog.form.failedField === "agents_token" ? dialog.form.failure : ""
                onEdited: (text) => dialog.form.agentsToken = text
                onSubmitted: dialog.form.submit()
            }
            WebLink {
                objectName: "connectorAgentsTokenPage"
                visible: dialog.form.tokenPageOffered
                text: dialog.form.tokenPageTitle
                onClicked: dialog.form.openTokenPage()
            }
            Words {
                objectName: "connectorAgentsPermissions"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: dialog.form.agentsPermissions
                quiet: true
            }
        }
        Words {
            objectName: "connectorFailure"
            Layout.fillWidth: true
            visible: dialog.form.failure !== "" && dialog.form.failedField === ""
            wrapMode: Text.Wrap
            text: "\u25b2 " + dialog.form.failure
            color: Look.toneInk("attention")
        }
        RowLayout {
            Layout.fillWidth: true
            ActionButton {
                objectName: "connectorUnchecked"
                visible: dialog.form.offersUnchecked
                text: "Save without checking"
                onClicked: dialog.form.submit(true)
            }
            Item { Layout.fillWidth: true }
            ActionButton { objectName: "connectorCancel"; text: "Cancel"; onClicked: dialog.form.close() }
            ActionButton {
                kind: "primary"
                objectName: "connectorSubmit"
                text: !dialog.form.checking ? dialog.form.submitTitle : dialog.form.submitTitle === "Save" ? "Saving\u2026" : "Checking\u2026"
                enabled: dialog.form.canSubmit && !dialog.form.checking
                onClicked: dialog.form.submit()
            }
        }
    }
}
