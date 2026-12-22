import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Shown over the focus pane whenever Switchyard Core cannot be reached.
Rectangle {
    id: pane
    objectName: "disconnectedPane"
    color: Kirigami.Theme.backgroundColor
    readonly property bool connecting: app.connectionState === "connecting" && app.connectionError === ""

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 30)
        spacing: Kirigami.Units.largeSpacing

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            icon.name: app.restarting ? "system-software-update" : pane.connecting ? "network-connect" : "network-disconnect"
            text: app.plainText(app.restarting ? "Switchyard is restarting\u2026" : pane.connecting ? "Connecting to Switchyard Core" : "Switchyard Core is not running")
            explanation: app.plainText(app.restarting
                ? "The update is being installed. Your agents keep running, and this page goes away when Switchyard is back."
                : pane.connecting
                ? "Waiting for " + app.socketPath
                : "The app shows live agents from Switchyard Core, the background service. It could not connect to " + app.socketPath + "."
                  + (app.connectionError !== "" ? "\n\n" + app.connectionError : ""))
        }
        PrimaryButton {
            objectName: "startCoreButton"
            Layout.alignment: Qt.AlignHCenter
            visible: !pane.connecting && !app.restarting
            enabled: !app.coreStarting
            text: app.coreStarting ? "Starting..." : "Start Switchyard Core"
            icon.name: "media-playback-start"
            onClicked: app.startCore()
            Accessible.description: "Runs systemctl --user start switchyard-core.service"
        }
        Kirigami.InlineMessage {
            objectName: "coreStartError"
            Layout.fillWidth: true
            visible: app.coreStartError !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not start Switchyard Core: " + app.coreStartError)
        }
        QQC2.Label {
            Layout.fillWidth: true
            visible: !pane.connecting && !app.restarting
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            opacity: 0.7
            text: "The app keeps retrying and reconnects on its own once Core is up. Agents keep running meanwhile."
        }
    }
}
