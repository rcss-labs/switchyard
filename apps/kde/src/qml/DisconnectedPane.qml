import QtQuick
import QtQuick.Layouts

/// Shown over the focus pane whenever Switchyard Core cannot be reached.
Rectangle {
    id: pane
    objectName: "disconnectedPane"
    color: Look.page
    readonly property bool connecting: app.connectionState === "connecting" && app.connectionError === ""
    readonly property bool down: !connecting && !app.restarting

    /// What went wrong, as it was said: it can be selected and copied.
    component Output: Rectangle {
        property alias text: words.text
        Layout.fillWidth: true
        implicitHeight: words.implicitHeight + Look.m * 2
        radius: Look.radius
        color: Look.side
        border.color: Look.line
        TextEdit {
            id: words
            x: Look.m; y: Look.m
            width: parent.width - Look.m * 2
            readOnly: true
            selectByMouse: true
            activeFocusOnTab: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
            color: Look.ink
            selectionColor: Brand.signalOrange
            selectedTextColor: Brand.carbon
            font.family: "monospace"
            font.pixelSize: Look.size(13)
        }
    }

    Flickable {
        anchors.fill: parent
        contentHeight: Math.max(height, column.implicitHeight + Look.xl * 2)
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        ColumnLayout {
            id: column
            anchors.horizontalCenter: parent.horizontalCenter
            y: Math.max(Look.xl, (parent.height - implicitHeight) / 2)
            width: Math.min(parent.width - Look.xl * 2, Look.size(520))
            spacing: Look.l

            EmptyNote {
                Layout.fillWidth: true
                iconName: app.restarting ? "system-software-update" : pane.connecting ? "network-connect" : "network-disconnect"
                title: app.restarting ? "Switchyard is restarting\u2026" : pane.connecting ? "Connecting to Switchyard Core" : "Switchyard Core is not running"
                text: app.restarting
                    ? "The update is being installed. Your agents keep running, and this page goes away when Switchyard is back."
                    : pane.connecting
                    ? "Waiting for " + app.socketPath
                    : "The app shows live agents from Switchyard Core, the background service. It could not connect to " + app.socketPath + "."
            }
            Output {
                objectName: "coreConnectionError"
                visible: pane.down && app.connectionError !== ""
                text: app.connectionError
            }
            ActionButton {
                objectName: "startCoreButton"
                kind: "primary"
                Layout.alignment: Qt.AlignHCenter
                visible: pane.down
                enabled: !app.coreStarting
                text: app.coreStarting ? "Starting..." : "Start Switchyard Core"
                icon.name: "media-playback-start"
                onClicked: app.startCore()
                Accessible.description: "Runs systemctl --user start switchyard-core.service"
            }
            ColumnLayout {
                Layout.fillWidth: true
                visible: app.coreStartError !== ""
                spacing: Look.s
                Words { text: "Could not start Switchyard Core"; color: Look.toneInk("bad"); font.weight: Font.DemiBold; Layout.fillWidth: true; wrapMode: Text.Wrap }
                Output {
                    objectName: "coreStartError"
                    text: app.coreStartError
                }
            }
            Words {
                Layout.fillWidth: true
                visible: pane.down
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                quiet: true
                small: true
                text: "The app keeps retrying and reconnects on its own once Core is up. Agents keep running meanwhile."
            }
        }
    }
}
