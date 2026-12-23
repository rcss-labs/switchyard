import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The one form of all services. Everything typed goes away with it.
SyDialog {
    id: dialog
    objectName: "connectorForm"
    readonly property var form: app.connectors
    readonly property var ink: Brand.status(Kirigami.Theme.backgroundColor.hslLightness < 0.5)
    readonly property bool jira: form.formFields.indexOf("site") >= 0
    title: form.formService === "" ? "" : form.formTitle
    preferredWidth: Kirigami.Units.gridUnit * 30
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
        spacing: Kirigami.Units.largeSpacing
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
            spacing: Kirigami.Units.smallSpacing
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
                contentItem: QQC2.Label {
                    textFormat: Text.PlainText
                    text: "\u2197 " + parent.text
                    font.underline: parent.hovered || parent.visualFocus
                    color: Kirigami.Theme.backgroundColor.hslLightness < 0.5 ? Brand.signalOrange : Brand.orangeText
                }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
            QQC2.Label {
                objectName: "connectorPermissions"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: dialog.form.permissions
                color: dialog.ink.quiet
            }
        }
        QQC2.Label {
            objectName: "connectorFailure"
            Layout.fillWidth: true
            visible: dialog.form.failure !== "" && dialog.form.failedField === ""
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: "\u25b2 " + dialog.form.failure
            color: dialog.ink.problem
        }
        RowLayout {
            Layout.fillWidth: true
            QQC2.Button {
                objectName: "connectorUnchecked"
                visible: dialog.form.offersUnchecked
                text: "Save without checking"
                onClicked: dialog.form.submit(true)
            }
            Item { Layout.fillWidth: true }
            QQC2.Button { objectName: "connectorCancel"; text: "Cancel"; onClicked: dialog.form.close() }
            PrimaryButton {
                objectName: "connectorSubmit"
                text: !dialog.form.checking ? dialog.form.submitTitle : dialog.form.submitTitle === "Save" ? "Saving\u2026" : "Checking\u2026"
                enabled: dialog.form.canSubmit && !dialog.form.checking
                onClicked: dialog.form.submit()
            }
        }
    }
}
