import QtQuick
import QtQuick.Layouts

/// Tunnels: a local port that reaches a port through a host (docs/api.md, "Tunnels"). Read while the Machine screen is.
Panel {
    id: card
    objectName: "tunnelsCard"
    visible: app.tunnels.supported
    title: "Tunnels"
    trailing: ActionButton { objectName: "tunnelNew"; text: card.adding ? "Cancel" : "New tunnel\u2026"; onClicked: card.adding = !card.adding }
    readonly property var tunnels: app.tunnels
    property bool adding: false
    // A tunnel goes through a host: this computer is none.
    readonly property var hosts: app.hostNames.filter((h) => h !== "local")
    // The form stays, with what was typed, until Core has taken it.
    Connections { target: card.tunnels; function onOpened() { card.adding = false } }
    component Plain: Words { wrapMode: Text.Wrap }

    Repeater {
        model: card.tunnels.notes
        Plain { required property string modelData; Layout.fillWidth: true; quiet: true; text: modelData }
    }
    GridLayout {
        visible: card.adding
        columns: 2
        columnSpacing: Look.m
        rowSpacing: Look.s
        Layout.fillWidth: true
        Plain { text: "Host" }
        Dropdown { id: host; objectName: "tunnelHost"; Accessible.name: "Host"; Layout.fillWidth: true; model: card.hosts }
        Plain { text: "Target there" }
        EntryField { id: target; Accessible.name: "Target there"; objectName: "tunnelTarget"; Layout.fillWidth: true; placeholderText: "127.0.0.1" }
        Plain { text: "Its port" }
        EntryField { id: port; Accessible.name: "Its port"; objectName: "tunnelPort"; Layout.fillWidth: true; inputMethodHints: Qt.ImhDigitsOnly }
        Plain { text: "Local port" }
        EntryField { id: local; Accessible.name: "Local port"; objectName: "tunnelLocal"; Layout.fillWidth: true; placeholderText: "the same when free" }
        Plain { text: "Name" }
        EntryField { id: name; Accessible.name: "Name"; objectName: "tunnelName"; Layout.fillWidth: true; maximumLength: 100 }
        Item { implicitWidth: 1; visible: none.visible }
        Plain { id: none; objectName: "tunnelNoHost"; visible: card.hosts.length === 0; Layout.fillWidth: true; quiet: true; text: "Add one on the Hosts screen." }
        Item { implicitWidth: 1 }
        ActionButton {
            kind: "primary"
            enabled: card.hosts.length > 0
            objectName: "tunnelOpenNew"
            text: "Open tunnel"
            onClicked: card.tunnels.openTunnel(host.currentText, target.text, port.text, local.text, name.text)
        }
    }
    Plain { objectName: "tunnelProblem"; visible: text !== ""; Layout.fillWidth: true; color: Look.toneInk("bad"); text: card.tunnels.problem }
    Plain { objectName: "tunnelSaid"; visible: text !== ""; Layout.fillWidth: true; quiet: true; text: card.tunnels.said }

    Repeater {
        model: card.tunnels.rows
        ColumnLayout {
            id: tunnel
            required property var row
            required property string key
            objectName: "tunnel_" + key
            Layout.fillWidth: true
            spacing: 0
            Plain { visible: tunnel.row.first; text: "Earlier"; font.weight: Font.DemiBold; quiet: true; Layout.topMargin: Look.s }
            Rectangle { Layout.fillWidth: true; Layout.topMargin: Look.xs; Layout.bottomMargin: Look.xs; implicitHeight: 1; color: Look.line; visible: !tunnel.row.first }
            // The buttons stand beside the text; a narrow card puts them under it.
            GridLayout {
                Layout.fillWidth: true
                columns: card.width >= Look.size(648) ? 2 : 1
                columnSpacing: Look.m
                rowSpacing: 0
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 0
                    spacing: 0
                    RowLayout {
                        Layout.fillWidth: true
                        Rectangle {
                            visible: !tunnel.row.earlier
                            implicitWidth: Look.size(10); implicitHeight: implicitWidth; radius: width / 2
                            color: tunnel.row.state === "open" ? "#22A355" : tunnel.row.state === "lost" ? "#D23C32" : Brand.signalOrange
                        }
                        Plain { Layout.fillWidth: true; Layout.preferredWidth: Math.ceil(implicitWidth); Layout.maximumWidth: Math.ceil(implicitWidth); wrapMode: Text.NoWrap; elide: Text.ElideRight; font.weight: Font.DemiBold; text: tunnel.row.name }
                        Plain { objectName: "tunnelState"; wrapMode: Text.NoWrap; quiet: true; text: tunnel.row.words }
                        Item { Layout.fillWidth: true; Layout.preferredWidth: 0 }
                    }
                    Plain { objectName: "tunnelRoute"; Layout.fillWidth: true; quiet: true; text: tunnel.row.route }
                    Plain { Layout.fillWidth: true; visible: text !== ""; opacity: 0.7; small: true; text: tunnel.row.under }
                }
                RowLayout {
                    Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
                    spacing: Look.s
                    ActionButton { objectName: "tunnelWeb"; visible: tunnel.row.web; text: "Open"; Accessible.name: "Open " + tunnel.row.name + " in the browser"; onClicked: card.tunnels.openWeb(tunnel.key) }
                    ActionButton { objectName: "tunnelCopy"; visible: tunnel.row.live; text: "Copy address"; Accessible.name: "Copy the address of " + tunnel.row.name; onClicked: card.tunnels.copy(tunnel.key) }
                    ActionButton { objectName: "tunnelTell"; visible: tunnel.row.live; text: "Tell an agent\u2026"; Accessible.name: "Tell an agent about " + tunnel.row.name; onClicked: picker.ask((session) => card.tunnels.tell(tunnel.key, session)) }
                    ActionButton { objectName: "tunnelAgain"; visible: tunnel.row.earlier || tunnel.row.state === "lost"; text: "Open again"; Accessible.name: "Open " + tunnel.row.name + " again"; onClicked: card.tunnels.reopen(tunnel.key) }
                    ActionButton { objectName: "tunnelClose"; visible: !tunnel.row.earlier; text: "Close"; Accessible.name: "Close " + tunnel.row.name; onClicked: card.tunnels.close(tunnel.key) }
                    ActionButton { objectName: "tunnelForget"; visible: tunnel.row.earlier; text: "Forget"; Accessible.name: "Forget " + tunnel.row.name; onClicked: card.tunnels.forget(tunnel.key) }
                }
            }
        }
    }
    AgentPicker { id: picker }
}
