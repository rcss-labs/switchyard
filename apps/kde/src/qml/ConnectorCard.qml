import QtQuick
import QtQuick.Layouts

/// The card of one service: whether it works, and what can be done about it. What is put inside are its own settings.
Card {
    id: card
    required property string service
    readonly property var info: app.connectors.cards[service] || ({ title: service, loaded: false, actions: [] })
    default property alias options: body.data

    function toneOf(shape) { return shape === "filled" ? "good" : shape === "warning" ? "attention" : "" }
    function act(id) {
        if (id === "connect" || id === "replace" || id === "edit") app.connectors.open(service)
        else if (id === "disconnect") confirm.open()
        else app.connectors.check(service)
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
        // The buttons go under the words when a narrow card has no room for both.
        GridLayout {
            Layout.fillWidth: true
            visible: app.connectors.supported && card.info.loaded
            columns: width >= Look.size(560) ? 2 : 1
            columnSpacing: Look.l
            rowSpacing: Look.s
            RowLayout {
                Layout.fillWidth: true
                spacing: Look.s
                Words {
                    Layout.alignment: Qt.AlignTop
                    text: card.info.shape === "filled" ? "\u25cf" : card.info.shape === "warning" ? "\u25b2" : "\u25cb"
                    color: Look.toneInk(card.toneOf(card.info.shape))
                    Accessible.ignored: true
                }
                Words {
                    objectName: "connectorWords-" + card.service
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    font.weight: Font.Medium
                    text: card.info.words || ""
                    Accessible.role: Accessible.StaticText
                    Accessible.name: card.info.title + ": " + text
                }
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                spacing: Look.s
                Repeater {
                    model: card.info.actions
                    delegate: ActionButton {
                        required property var modelData
                        readonly property bool main: modelData.id === "connect" || modelData.id === "replace"
                        readonly property bool busy: card.info.checking === true && (modelData.id === "again" || modelData.id === "now")
                        objectName: "connector-" + modelData.id + "-" + card.service
                        kind: main ? "primary" : "normal"
                        text: busy ? "Checking..." : modelData.title
                        enabled: !busy
                        Accessible.name: busy ? "Checking " + card.info.title : modelData.name
                        onClicked: card.act(modelData.id)
                    }
                }
            }
        }
        Words {
            objectName: "connectorNote-" + card.service
            Layout.fillWidth: true
            visible: (card.info.note || "") !== ""
            wrapMode: Text.Wrap
            text: "\u25b2 " + (card.info.note || "")
            color: Look.toneInk("attention")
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
        title: "Disconnect " + card.info.title
        onOpened: buttons.focusCancel()
        ColumnLayout {
            spacing: Look.l
            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; text: app.connectors.disconnectMessage(card.service) }
            DialogButtons {
                id: buttons
                objectName: "connectorDisconnectButtons"
                acceptText: "Disconnect"
                destructive: true
                onRejected: confirm.close()
                onAccepted: { confirm.close(); app.connectors.disconnectService(card.service) }
            }
        }
    }
}
