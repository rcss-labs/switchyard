import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The card of one service: whether it works, and what can be done about it. What is put inside are its own settings.
Rectangle {
    id: card
    required property string service
    readonly property var info: app.connectors.cards[service] || ({ title: service, loaded: false, actions: [] })
    readonly property var ink: Brand.status(Kirigami.Theme.backgroundColor.hslLightness < 0.5)
    default property alias options: body.data

    Layout.fillWidth: true
    implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
    radius: Kirigami.Units.cornerRadius
    color: "transparent"
    border.width: 1
    border.color: Qt.alpha(Kirigami.Theme.textColor, 0.22)

    function inkOf(shape) { return shape === "filled" ? ink.ok : shape === "warning" ? ink.problem : ink.quiet }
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
        flick.contentY = Math.max(0, Math.min(y - Kirigami.Units.largeSpacing, flick.contentHeight - flick.height))
        app.connectors.focus("")
    }
    onVisibleChanged: if (visible) scrollLater.restart()
    Component.onCompleted: scrollLater.restart()
    Connections { target: app.connectors; function onFocusedChanged() { scrollLater.restart() } }
    // After the page is laid out.
    Timer { id: scrollLater; interval: 200; onTriggered: card.reveal() }

    ColumnLayout {
        id: column
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Heading { level: 4; textFormat: Text.PlainText; text: card.info.title }
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            visible: !app.connectors.supported
            text: "This version of Switchyard Core cannot store tokens from the app. Set them with the yard command."
            color: card.ink.quiet
        }
        QQC2.Label { visible: app.connectors.supported && !card.info.loaded; text: "Asking Core..."; color: card.ink.quiet }
        // The buttons go under the words when a narrow card has no room for both.
        GridLayout {
            id: state
            Layout.fillWidth: true
            visible: app.connectors.supported && card.info.loaded
            columns: width >= Kirigami.Units.gridUnit * 38 ? 2 : 1
            columnSpacing: Kirigami.Units.largeSpacing
            rowSpacing: Kirigami.Units.smallSpacing
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label {
                    Layout.alignment: Qt.AlignTop
                    textFormat: Text.PlainText
                    text: card.info.shape === "filled" ? "\u25cf" : card.info.shape === "warning" ? "\u25b2" : "\u25cb"
                    color: card.inkOf(card.info.shape)
                    Accessible.ignored: true
                }
                QQC2.Label {
                    objectName: "connectorWords-" + card.service
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    font.bold: true
                    text: card.info.words || ""
                    Accessible.name: card.info.title + ": " + text
                }
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                spacing: Kirigami.Units.smallSpacing
                Repeater {
                    model: card.info.actions
                    delegate: RowLayout {
                        id: action
                        required property var modelData
                        readonly property bool main: modelData.id === "connect" || modelData.id === "replace"
                        readonly property bool busy: card.info.checking === true && (modelData.id === "again" || modelData.id === "now")
                        PrimaryButton {
                            objectName: action.main ? "connector-" + action.modelData.id + "-" + card.service : ""
                            visible: action.main
                            text: action.modelData.title
                            Accessible.name: action.modelData.name
                            onClicked: card.act(action.modelData.id)
                        }
                        QQC2.Button {
                            objectName: action.main ? "" : "connector-" + action.modelData.id + "-" + card.service
                            visible: !action.main
                            text: action.busy ? "Checking..." : action.modelData.title
                            enabled: !action.busy
                            Accessible.name: action.busy ? "Checking " + card.info.title : action.modelData.name
                            onClicked: card.act(action.modelData.id)
                        }
                    }
                }
            }
        }
        QQC2.Label {
            objectName: "connectorNote-" + card.service
            Layout.fillWidth: true
            visible: (card.info.note || "") !== ""
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: "\u25b2 " + (card.info.note || "")
            color: card.ink.problem
        }
        ColumnLayout { id: body; Layout.fillWidth: true; spacing: Kirigami.Units.smallSpacing; visible: children.length > 0 }
    }

    SyDialog {
        id: confirm
        objectName: "connectorDisconnectDialog"
        title: "Disconnect " + card.info.title
        onOpened: buttons.focusCancel()
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: app.connectors.disconnectMessage(card.service) }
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
