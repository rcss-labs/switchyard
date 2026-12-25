import QtQuick
import QtQuick.Layouts

/// The card of one service: whether each of its logins works, and what can be done about it. What is put inside are its
/// own settings.
Card {
    id: card
    required property string service
    /// Yumdrake has two logins on one card; every other service has one.
    property var logins: [service]
    /// The login the question about disconnecting is about.
    property string leaving: ""
    readonly property var info: app.connectors.cards[service] || ({ title: service, loaded: false, actions: [] })
    /// What "Connect" does; a card with choices of its own saves them first.
    property var connectLogin: (login) => app.connectors.open(login)
    default property alias options: body.data

    function toneOf(shape) { return shape === "filled" ? "good" : shape === "warning" ? "attention" : "" }
    function act(id, login) {
        if (id === "connect" || id === "replace" || id === "edit") connectLogin(login)
        else if (id === "cancel") app.connectors.cancelAws()
        else if (id === "disconnect") { leaving = login; confirm.open() }
        else app.connectors.check(login)
    }
    /// The Inbox and the notification send the owner here: the page scrolls to the card.
    function reveal() {
        if (app.connectors.focused !== service || !visible) return
        let flick = card.parent
        while (flick && flick.contentY === undefined) flick = flick.parent
        if (!flick) return
        const y = card.mapToItem(flick.contentItem, 0, 0).y
        flick.contentY = Math.max(0, Math.min(y - Look.l, flick.contentHeight - flick.height))
        app.connectors.focus("")
    }
    onVisibleChanged: if (visible) scrollLater.restart()
    Component.onCompleted: scrollLater.restart()

    ColumnLayout {
        Layout.fillWidth: true
        Layout.margins: Look.l
        spacing: Look.s
        Connections { target: app.connectors; function onFocusedChanged() { scrollLater.restart() } }
        // After the page is laid out.
        Timer { id: scrollLater; interval: 200; onTriggered: card.reveal() }

        Words { text: card.info.title; font.weight: Font.DemiBold; font.pixelSize: Look.size(15) }
        Words {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            visible: !app.connectors.supported
            quiet: true
            text: "This version of Switchyard Core cannot store tokens from the app. Set them with the yard command."
        }
        Words { visible: app.connectors.supported && !card.info.loaded; quiet: true; text: "Asking Core..." }
        Repeater {
            model: card.logins
            delegate: ColumnLayout {
                id: login
                required property string modelData
                readonly property var info: app.connectors.cards[modelData] || ({ title: card.info.title, loaded: false, actions: [] })
                Layout.fillWidth: true
                spacing: Look.s
                visible: app.connectors.supported && info.loaded
                // The buttons go under the words when a narrow card has no room for both.
                GridLayout {
                    Layout.fillWidth: true
                    columns: width >= Look.size(560) ? 2 : 1
                    columnSpacing: Look.l
                    rowSpacing: Look.s
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Look.s
                        Words {
                            Layout.alignment: Qt.AlignTop
                            text: login.info.shape === "filled" ? "\u25cf" : login.info.shape === "warning" ? "\u25b2" : "\u25cb"
                            color: Look.toneInk(card.toneOf(login.info.shape))
                            Accessible.ignored: true
                        }
                        Words {
                            objectName: "connectorWords-" + login.modelData
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            font.weight: Font.Medium
                            text: login.info.words || ""
                            Accessible.role: Accessible.StaticText
                            Accessible.name: login.info.title + ": " + text
                        }
                    }
                    RowLayout {
                        Layout.alignment: Qt.AlignRight
                        spacing: Look.s
                        Repeater {
                            model: login.info.actions
                            delegate: ActionButton {
                                required property var modelData
                                readonly property bool main: modelData.id === "connect" || modelData.id === "replace"
                                readonly property bool busy: login.info.checking === true && (modelData.id === "again" || modelData.id === "now")
                                objectName: "connector-" + modelData.id + "-" + login.modelData
                                kind: main ? "primary" : "normal"
                                text: busy ? "Checking..." : modelData.title
                                enabled: !busy
                                Accessible.name: busy ? "Checking " + login.info.named : modelData.name
                                onClicked: card.act(modelData.id, login.modelData)
                            }
                        }
                    }
                }
                Words {
                    objectName: "connectorNote-" + login.modelData
                    Layout.fillWidth: true
                    visible: (login.info.note || "") !== ""
                    wrapMode: Text.Wrap
                    text: "\u25b2 " + (login.info.note || "")
                    color: Look.toneInk("attention")
                }
                Words {
                    objectName: "connectorAbout-" + login.modelData
                    Layout.fillWidth: true
                    visible: text !== ""
                    wrapMode: Text.Wrap
                    text: login.info.about || ""
                    quiet: true
                }
            }
        }
    }
    ColumnLayout {
        id: body
        Layout.fillWidth: true
        spacing: 0
        visible: children.length > 0
    }

    SyDialog {
        id: confirm
        objectName: "connectorDisconnectDialog"
        title: "Disconnect " + card.info.title + (card.logins.length < 2 ? "" : card.leaving === card.service ? " (Inbox)" : " (Agents)") + "?"
        onOpened: buttons.focusCancel()
        ColumnLayout {
            spacing: Look.l
            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; text: card.leaving === "" ? "" : app.connectors.disconnectMessage(card.leaving) }
            DialogButtons {
                id: buttons
                objectName: "connectorDisconnectButtons"
                acceptText: "Disconnect"
                destructive: true
                onRejected: confirm.close()
                onAccepted: { confirm.close(); app.connectors.disconnectService(card.leaving) }
            }
        }
    }
}
