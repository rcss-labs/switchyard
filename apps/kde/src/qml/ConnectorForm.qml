import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// The one form of all services. Everything typed goes away with it.
SyDialog {
    id: dialog
    objectName: "connectorForm"
    readonly property var form: app.connectors
    readonly property bool jira: form.formFields.indexOf("site") >= 0
    title: form.formService === "" ? "" : form.formTitle
    preferredWidth: Look.size(520)
    closePolicy: QQC2.Popup.CloseOnEscape

    function fieldNamed(name) { return name === "site" ? site : name === "email" ? email : token }
    function take() { const first = form.firstEmptyField(); (first === "" ? token : fieldNamed(first)).input.forceActiveFocus() }
    function sync() {
        if (form.formService !== "" && !opened) { token.revealed = false; open() }
        else if (form.formService === "" && opened) close()
    }
    onOpened: Qt.callLater(take)
    onClosed: { token.revealed = false; form.close() }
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
            name: "site"; label: "Site"; placeholder: "team.atlassian.net"
            visible: dialog.jira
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
            visible: dialog.jira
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
                name: "token"; label: "Token"; placeholder: "Paste the token"
                secret: true
                value: dialog.form.token
                hint: dialog.form.tokenHint
                readOnly: dialog.form.checking
                error: dialog.form.failedField === "token" ? dialog.form.failure : ""
                onEdited: (text) => dialog.form.token = text
                onSubmitted: dialog.form.submit()
            }
            QQC2.AbstractButton {
                objectName: "connectorTokenPage"
                text: dialog.form.tokenPageTitle
                activeFocusOnTab: true
                Accessible.role: Accessible.Link
                Accessible.name: text
                onClicked: dialog.form.openTokenPage()
                contentItem: Words {
                    text: "\u2197 " + parent.text
                    font.underline: parent.hovered || parent.visualFocus
                    color: Look.toneInk("attention")
                }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
            Words {
                objectName: "connectorPermissions"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: dialog.form.permissions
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
