import QtQuick
import QtQuick.Layouts

/// Settings > Sources: Google Calendar. The client, the accounts and their calendars, and when a meeting holds
/// notifications. Every switch is stored at once; the rules are in C++ (calendar.h).
Card {
    id: card
    objectName: "calendarCard"
    visible: app.calendar.supported

    readonly property var model: app.calendar
    readonly property var accounts: model.accounts
    readonly property var switches: model.switches
    readonly property bool hasClient: model.clientId !== ""
    property bool changing: false
    readonly property bool none: model.listed && !hasClient
    readonly property bool form: none || changing
    /// A secret went with the save that is on its way; a failed one leaves the field empty.
    property bool secretSent: false
    property bool secretLost: false
    property string idDraft: ""
    property string secretDraft: ""
    readonly property string revoke: "https://myaccount.google.com/connections"

    function send() {
        if (model.saving || secretLost || idDraft.trim() === "") return
        secretSent = secretDraft.trim() !== ""
        model.setClient(idDraft, secretDraft)
        secretDraft = ""
        secret.revealed = false
    }
    function stopChanging() { changing = false; idDraft = ""; secretDraft = ""; secretSent = false; secretLost = false; secret.revealed = false }
    Connections {
        target: app.calendar
        function onClientSaved() { card.stopChanging() }
        function onClientFailed() { card.secretLost = card.secretSent }
    }
    // The card opened: Core is asked, and may ask Google.
    onVisibleChanged: {
        if (!visible) { stopChanging(); return }
        model.refresh()
        scrollLater.restart()
    }

    /// The row above the Inbox and a notification send the owner here: the page scrolls to the card.
    function reveal() {
        if (app.connectors.focused !== "calendar" || !visible) return
        let flick = card.parent
        while (flick && flick.contentY === undefined) flick = flick.parent
        if (!flick) return
        const y = card.mapToItem(flick.contentItem, 0, 0).y
        flick.contentY = Math.max(0, Math.min(y - Look.l, flick.contentHeight - flick.height))
        app.connectors.focus("")
    }
    Component.onCompleted: scrollLater.restart()
    // The card is longer than a window: what gets the keyboard is brought into sight.
    readonly property Item keyboardAt: Window.activeFocusItem
    onKeyboardAtChanged: {
        let flick = card.parent, inside = keyboardAt
        while (inside && inside !== card) inside = inside.parent
        while (flick && flick.contentY === undefined) flick = flick.parent
        if (!inside || !flick) return
        const top = keyboardAt.mapToItem(flick.contentItem, 0, 0).y
        if (top - Look.m < flick.contentY) flick.contentY = Math.max(0, top - Look.m)
        else if (top + keyboardAt.height + Look.m > flick.contentY + flick.height) flick.contentY = top + keyboardAt.height + Look.m - flick.height
    }

    component Line: Words {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.m
        wrapMode: Text.Wrap
    }
    component Divider: Rectangle {
        Layout.fillWidth: true
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        implicitHeight: 1
        color: Look.line
    }
    component Inset: RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.m
        spacing: Look.m
    }
    component Switch: SwitchRow {
        id: line
        property string key
        onToggled: card.model.setSwitch(key, checked)
        Binding { target: line; property: "checked"; value: card.switches[line.key] === true; restoreMode: Binding.RestoreNone }
    }

    Connections { target: app.connectors; function onFocusedChanged() { scrollLater.restart() } }
    // After the page is laid out.
    Timer { id: scrollLater; interval: 200; onTriggered: card.reveal() }

    Inset {
        Layout.topMargin: Look.l
        Words {
            Layout.fillWidth: true
            text: "Google Calendar"
            font.weight: Font.DemiBold
            font.pixelSize: Look.size(15)
            Accessible.role: Accessible.Heading
            Accessible.name: text
        }
        Words {
            text: card.model.connected ? "\u25cf" : "\u25cb"
            color: Look.toneInk(card.model.connected ? "good" : "")
            Accessible.ignored: true
        }
        Words {
            objectName: "calendarWords"
            text: card.model.connected ? "Connected" : "Not connected"
            font.weight: Font.Medium
        }
    }
    Line {
        objectName: "calendarFailure"
        visible: card.model.failure !== ""
        text: "\u25b2 " + card.model.failure
        color: Look.toneInk("bad")
        Accessible.role: Accessible.AlertMessage
        Accessible.name: card.model.failure
    }

    // ---- the client ----
    Line {
        objectName: "calendarSteps"
        visible: card.none
        text: "1. Make a project in Google Cloud.\n2. Switch on the Google Calendar API.\n3. Set up the consent screen as \"External\" and publish it (\"In production\").\n4. Create a client of type \"Desktop app\".\n5. Paste its ID and secret here."
    }
    WebLink {
        objectName: "calendarConsole"
        visible: card.form
        Layout.leftMargin: Look.l
        Layout.bottomMargin: Look.m
        text: "Open Google Cloud"
        onClicked: app.openWebLink("https://console.cloud.google.com/")
    }
    ColumnLayout {
        visible: card.form
        Layout.fillWidth: true
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.m
        spacing: Look.m
        FormField {
            name: "calendarId"
            inputName: "calendarClientId"
            label: "Client ID"
            placeholder: "Ends in .apps.googleusercontent.com"
            value: card.idDraft
            onEdited: (text) => card.idDraft = text
            onSubmitted: card.send()
        }
        FormField {
            id: secret
            name: "calendarSecret"
            inputName: "calendarSecret"
            revealName: "calendarReveal"
            what: "client secret"
            label: "Client secret"
            placeholder: "Paste the secret"
            secret: true
            value: card.secretDraft
            onEdited: (text) => { card.secretDraft = text; card.secretLost = false }
            onSubmitted: card.send()
        }
        Words {
            objectName: "calendarSecretHint"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            wrapMode: Text.Wrap
            visible: text !== ""
            quiet: !card.secretLost
            color: card.secretLost ? Look.toneInk("attention") : Look.quiet
            text: card.secretLost ? "Paste the secret again."
                : card.hasClient && card.secretDraft.trim() === "" ? "Without a secret the stored one is removed." : ""
        }
    }
    Inset {
        visible: card.form
        Item { Layout.fillWidth: true }
        ActionButton {
            objectName: "calendarClientCancel"
            visible: card.changing
            text: "Cancel"
            onClicked: card.stopChanging()
        }
        ActionButton {
            objectName: "calendarClientSave"
            kind: "primary"
            text: card.model.saving ? "Saving\u2026" : "Save"
            enabled: !card.model.saving && !card.secretLost && card.idDraft.trim() !== ""
            Accessible.name: "Save the client"
            onClicked: card.send()
        }
    }
    Inset {
        visible: !card.form
        Words { text: "Client"; font.weight: Font.Medium }
        Words {
            objectName: "calendarClientShown"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            elide: Text.ElideMiddle
            quiet: true
            text: card.model.clientId
        }
        ActionButton {
            objectName: "calendarChange"
            text: "Change"
            Accessible.name: "Change the client"
            onClicked: { card.idDraft = card.model.clientId; card.changing = true }
        }
    }
    Line {
        objectName: "calendarUnverified"
        visible: card.model.listed && card.accounts.length === 0
        quiet: true
        text: "Google will say it has not verified this app. It is your own project."
    }

    // ---- accounts ----
    Divider { visible: card.hasClient }
    Repeater {
        model: card.accounts.length
        ColumnLayout {
            id: account
            required property int index
            readonly property var info: card.accounts[index] || ({ account: "", stateText: "", problem: "", refused: false, connected: false, calendars: [] })
            Layout.fillWidth: true
            Layout.topMargin: Look.m
            Layout.bottomMargin: Look.xs
            spacing: Look.s
            Inset {
                Layout.bottomMargin: 0
                Words {
                    objectName: "calendarAccount-" + account.info.account
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    font.weight: Font.DemiBold
                    text: account.info.account
                }
                Words {
                    objectName: "calendarState-" + account.info.account
                    text: account.info.stateText
                    color: Look.toneInk(account.info.connected ? "good" : "attention")
                    Accessible.role: Accessible.StaticText
                    Accessible.name: account.info.account + ": " + text
                }
                ActionButton {
                    objectName: "calendarSignIn-" + account.info.account
                    visible: account.info.refused
                    kind: "primary"
                    text: "Sign in"
                    enabled: !card.model.saving
                    Accessible.name: "Sign in to " + account.info.account
                    onClicked: card.model.signIn()
                }
                ActionButton {
                    objectName: "calendarRemove-" + account.info.account
                    text: "Remove"
                    Accessible.name: "Remove " + account.info.account
                    onClicked: card.model.removeAccount(account.info.account)
                }
            }
            Line {
                objectName: "calendarProblem-" + account.info.account
                Layout.bottomMargin: 0
                visible: account.info.problem !== ""
                text: "\u25b2 " + account.info.problem
                color: Look.toneInk("attention")
            }
            Repeater {
                model: account.info.calendars.length
                Inset {
                    id: calendar
                    required property int index
                    readonly property var info: account.info.calendars[index] || ({ id: "", name: "", on: false })
                    Layout.leftMargin: Look.l + Look.l
                    Layout.bottomMargin: 0
                    Words {
                        objectName: "calendarName-" + calendar.info.id
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        text: calendar.info.name
                    }
                    Toggle {
                        id: toggle
                        objectName: "calendarSwitch-" + calendar.info.id
                        Accessible.name: calendar.info.name + " of " + account.info.account
                        onToggled: card.model.setCalendarOn(account.info.account, calendar.info.id, checked)
                        Binding { target: toggle; property: "checked"; value: calendar.info.on; restoreMode: Binding.RestoreNone }
                    }
                }
            }
        }
    }
    Line {
        objectName: "calendarSignInProblem"
        Layout.topMargin: Look.m
        Layout.bottomMargin: 0
        visible: card.hasClient && card.model.signInProblem !== ""
        text: "\u25b2 " + card.model.signInProblem
        color: Look.toneInk("attention")
        Accessible.role: Accessible.AlertMessage
        Accessible.name: card.model.signInProblem
    }
    Inset {
        visible: card.hasClient
        Layout.topMargin: Look.m
        Words {
            objectName: "calendarWaiting"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            wrapMode: Text.Wrap
            visible: card.model.waiting
            text: "Waiting for the sign-in in your browser\u2026"
        }
        Item { visible: !card.model.waiting; Layout.fillWidth: true }
        ActionButton {
            objectName: "calendarCancel"
            visible: card.model.cancellable
            text: "Cancel"
            Accessible.name: "Cancel the sign-in"
            onClicked: card.model.cancelSignIn()
        }
        ActionButton {
            objectName: "calendarAdd"
            visible: !card.model.waiting
            kind: card.accounts.length === 0 ? "primary" : "normal"
            text: "Add account"
            enabled: !card.model.saving
            onClicked: card.model.signIn()
        }
    }
    Line {
        visible: card.accounts.length > 0
        Layout.bottomMargin: Look.xs
        quiet: true
        text: "Remove and Disconnect delete the login here. To withdraw the permission at Google too:"
    }
    WebLink {
        objectName: "calendarRevoke"
        visible: card.accounts.length > 0
        Layout.leftMargin: Look.l
        Layout.bottomMargin: Look.m
        text: "myaccount.google.com/connections"
        onClicked: app.openWebLink(card.revoke)
    }

    // ---- what a meeting does ----
    Switch {
        visible: card.hasClient
        key: "hold"
        switchName: "calendarHold"
        label: "Hold notifications during meetings"
    }
    Switch {
        visible: card.hasClient
        key: "without_guests"
        switchName: "calendarWithoutGuests"
        label: "Also events without guests"
    }
    Switch {
        visible: card.hasClient
        key: "focus_time"
        switchName: "calendarFocusTime"
        label: "Also focus time"
    }
    Switch {
        visible: card.hasClient
        key: "before"
        switchName: "calendarBefore"
        label: "Tell me before a meeting when agents wait"
        hint: (card.switches.minutes || 10) + " min"
    }
    Divider { visible: card.hasClient }
    Inset {
        visible: card.hasClient
        Layout.topMargin: Look.m
        Words {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            wrapMode: Text.Wrap
            quiet: true
            text: "Checked every 5 minutes. Read only."
        }
        ActionButton {
            objectName: "calendarDisconnect"
            kind: "danger"
            text: "Disconnect"
            Accessible.name: "Disconnect Google Calendar"
            onClicked: confirm.open()
        }
    }

    SyDialog {
        id: confirm
        objectName: "calendarDisconnectDialog"
        title: "Disconnect Google Calendar?"
        onOpened: buttons.focusCancel()
        ColumnLayout {
            spacing: Look.l
            Words {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "The client, every account and every login are removed here. To withdraw the permission at Google too, go to " + card.revoke + "."
            }
            DialogButtons {
                id: buttons
                objectName: "calendarDisconnectButtons"
                acceptText: "Disconnect"
                destructive: true
                onRejected: confirm.close()
                onAccepted: { confirm.close(); card.stopChanging(); card.model.disconnectCalendar() }
            }
        }
    }
}
