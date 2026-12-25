import QtQuick
import QtQuick.Layouts

/// What agents left running: servers and containers (app.running). Stop ends exactly its row, on the click.
Panel {
    id: card
    objectName: "leftRunning"
    title: "Left running"
    visible: app.running.supported
    /// The screen it lies on is looked at.
    property bool looked: false
    onLookedChanged: app.running.setShown(looked)
    Component.onCompleted: app.running.setShown(looked)
    Component.onDestruction: app.running.setShown(false)
    readonly property var view: app.running.revision >= 0 ? app.running.view : ({})

    // Rows keep their places while the pointer is on the card.
    HoverHandler { onHoveredChanged: app.running.setHeld(hovered) }
    PlainLine { Layout.fillWidth: true; color: Look.toneInk("bad"); text: card.view.error || "" }
    PlainLine { Layout.fillWidth: true; color: Look.quiet; text: card.view.empty ? "Nothing of an agent is listening." : card.view.loaded || card.view.error ? "" : "Looking\u2026" }
    Repeater {
        model: app.running.rowIds
        ColumnLayout {
            id: delegate
            required property string copyId
            readonly property var row: app.running.revision >= 0 ? app.running.item(copyId) : ({})
            objectName: "running_" + copyId
            Layout.fillWidth: true
            spacing: 0
            Rectangle { Layout.fillWidth: true; Layout.topMargin: Look.s; Layout.bottomMargin: Look.s; implicitHeight: 1; color: Look.line }
            PlainLine {
                Layout.fillWidth: true
                font.weight: Font.DemiBold
                text: (delegate.row.name || "") + (delegate.row.host ? " on " + delegate.row.host : "") + (delegate.row.container ? " \u00b7 container " + delegate.row.image : "")
            }
            Repeater {
                model: delegate.row.where || []
                PlainLine { required property string modelData; Layout.fillWidth: true; font.family: "monospace"; text: modelData }
            }
            PlainLine { Layout.fillWidth: true; opacity: delegate.row.byFolder ? 0.6 : 1; text: delegate.row.owner || "" }
            PlainLine {
                Layout.fillWidth: true
                color: Look.quiet
                font.pixelSize: Look.small
                text: [delegate.row.chain || "", delegate.row.since || "", delegate.row.container ? "" : (delegate.row.memory || ""), delegate.row.folder || ""].filter(t => t !== "").join(" \u00b7 ")
            }
            PlainLine { Layout.fillWidth: true; font.pixelSize: Look.small; text: delegate.row.below || "" }
            PlainLine { objectName: "runningProblem_" + delegate.copyId; Layout.fillWidth: true; color: Look.toneInk("attention"); text: delegate.row.problem || "" }
            Flow {
                Layout.fillWidth: true
                Layout.topMargin: Look.s
                spacing: Look.s
                visible: !delegate.row.ended
                Repeater {
                    model: delegate.row.urls || []
                    ActionButton {
                        required property var modelData
                        required property int index
                        objectName: "runningOpen_" + delegate.copyId + (index ? "_" + modelData.port : "")
                        text: (delegate.row.urls || []).length > 1 ? "Open :" + modelData.port : "Open"
                        icon.name: "internet-services"
                        onClicked: app.openLink(modelData.url)
                    }
                }
                Repeater {
                    model: app.tunnels.supported ? delegate.row.here || [] : []
                    ActionButton {
                        required property var modelData
                        required property int index
                        objectName: "runningHere_" + delegate.copyId + (index ? "_" + modelData.port : "")
                        text: (delegate.row.here || []).length > 1 ? "Open here :" + modelData.port : "Open here"
                        icon.name: "internet-services"
                        onClicked: app.tunnels.openHere(delegate.row.hostName, modelData.target, modelData.port)
                    }
                }
                ActionButton { objectName: "runningCopy_" + delegate.copyId; visible: !!delegate.row.address; text: "Copy address"; icon.name: "edit-copy"; onClicked: app.running.copyAddress(delegate.copyId) }
                ActionButton { objectName: "runningStop_" + delegate.copyId; text: delegate.row.stopping ? "Stopping\u2026" : "Stop"; icon.name: "process-stop"; onClicked: app.running.stop(delegate.copyId) }
                ActionButton { objectName: "runningForce_" + delegate.copyId; visible: delegate.row.canForce === true; text: "Stop by force"; onClicked: app.running.stop(delegate.copyId, true) }
            }
        }
    }
    Repeater {
        model: card.view.notes || []
        PlainLine { required property string modelData; Layout.fillWidth: true; font.pixelSize: Look.small; text: modelData }
    }
    PlainLine { Layout.fillWidth: true; font.pixelSize: Look.small; text: card.view.notListed || "" }
    PlainLine { Layout.fillWidth: true; color: Look.quiet; font.pixelSize: Look.small; text: app.hostNames.length > 1 ? "Containers on hosts are not listed." : "" /* "local" is always first */ }
}
