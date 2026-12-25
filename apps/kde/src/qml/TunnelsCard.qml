import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Tunnels: a local port that reaches a port through a host (docs/api.md, "Tunnels"). Read while the Machine screen is.
Panel {
    id: card
    objectName: "tunnelsCard"
    visible: app.tunnels.supported
    title: "Tunnels"
    trailing: QQC2.Button { objectName: "tunnelNew"; text: card.adding ? "Cancel" : "New tunnel\u2026"; onClicked: card.adding = !card.adding }
    readonly property var tunnels: app.tunnels
    property bool adding: false
    // A tunnel goes through a host: this computer is none.
    readonly property var hosts: app.hostNames.filter((h) => h !== "local")
    // The form stays, with what was typed, until Core has taken it.
    Connections { target: card.tunnels; function onOpened() { card.adding = false } }
    component Plain: QQC2.Label { textFormat: Text.PlainText; wrapMode: Text.Wrap }

    Repeater {
        model: card.tunnels.notes
        Plain { required property string modelData; Layout.fillWidth: true; opacity: 0.7; text: modelData }
    }
    GridLayout {
        visible: card.adding
        columns: 2
        Layout.fillWidth: true
        Plain { text: "Host" }
        QQC2.ComboBox { id: host; objectName: "tunnelHost"; Layout.fillWidth: true; model: card.hosts }
        Plain { text: "Target there" }
        QQC2.TextField { id: target; objectName: "tunnelTarget"; Layout.fillWidth: true; placeholderText: "127.0.0.1" }
        Plain { text: "Its port" }
        QQC2.TextField { id: port; objectName: "tunnelPort"; Layout.fillWidth: true; inputMethodHints: Qt.ImhDigitsOnly }
        Plain { text: "Local port" }
        QQC2.TextField { id: local; objectName: "tunnelLocal"; Layout.fillWidth: true; placeholderText: "the same when free" }
        Plain { text: "Name" }
        QQC2.TextField { id: name; objectName: "tunnelName"; Layout.fillWidth: true; maximumLength: 100 }
        Item { implicitWidth: 1; visible: none.visible }
        Plain { id: none; objectName: "tunnelNoHost"; visible: card.hosts.length === 0; Layout.fillWidth: true; opacity: 0.8; text: "Add one on the Hosts screen." }
        Item { implicitWidth: 1 }
        QQC2.Button {
            enabled: card.hosts.length > 0
            objectName: "tunnelOpenNew"
            text: "Open tunnel"
            onClicked: card.tunnels.openTunnel(host.currentText, target.text, port.text, local.text, name.text)
        }
    }
    Plain { objectName: "tunnelProblem"; visible: text !== ""; Layout.fillWidth: true; color: Brand.tone(Kirigami.Theme.backgroundColor.hslLightness < 0.5, "bad", Kirigami.Theme.textColor); text: card.tunnels.problem }
    Plain { objectName: "tunnelSaid"; visible: text !== ""; Layout.fillWidth: true; opacity: 0.8; text: card.tunnels.said }

    Repeater {
        model: card.tunnels.rows
        ColumnLayout {
            id: tunnel
            required property var row
            required property string key
            objectName: "tunnel_" + key
            Layout.fillWidth: true
            spacing: 0
            Plain { visible: tunnel.row.first; text: "Earlier"; font.bold: true; opacity: 0.7; Layout.topMargin: Kirigami.Units.smallSpacing }
            Kirigami.Separator { Layout.fillWidth: true; visible: !tunnel.row.first; opacity: 0.5 }
            // The buttons stand beside the text; a narrow card puts them under it.
            GridLayout {
                Layout.fillWidth: true
                columns: card.width >= Kirigami.Units.gridUnit * 36 ? 2 : 1
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: 0
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 0
                    spacing: 0
                    RowLayout {
                        Layout.fillWidth: true
                        Rectangle {
                            visible: !tunnel.row.earlier
                            implicitWidth: Kirigami.Units.gridUnit * 0.55; implicitHeight: implicitWidth; radius: width / 2
                            color: tunnel.row.state === "open" ? "#22A355" : tunnel.row.state === "lost" ? "#D23C32" : Brand.signalOrange
                        }
                        Plain { Layout.fillWidth: true; Layout.preferredWidth: Math.ceil(implicitWidth); Layout.maximumWidth: Math.ceil(implicitWidth); wrapMode: Text.NoWrap; elide: Text.ElideRight; font.bold: true; text: tunnel.row.name }
                        Plain { objectName: "tunnelState"; wrapMode: Text.NoWrap; opacity: 0.7; text: tunnel.row.words }
                        Item { Layout.fillWidth: true; Layout.preferredWidth: 0 }
                    }
                    Plain { objectName: "tunnelRoute"; Layout.fillWidth: true; opacity: 0.8; text: tunnel.row.route }
                    Plain { Layout.fillWidth: true; visible: text !== ""; opacity: 0.7; font: Kirigami.Theme.smallFont; text: tunnel.row.under }
                }
                RowLayout {
                    Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
                    spacing: Kirigami.Units.smallSpacing
                    QQC2.Button { objectName: "tunnelWeb"; visible: tunnel.row.web; text: "Open"; Accessible.name: "Open " + tunnel.row.name + " in the browser"; onClicked: card.tunnels.openWeb(tunnel.key) }
                    QQC2.Button { objectName: "tunnelCopy"; visible: tunnel.row.live; text: "Copy address"; Accessible.name: "Copy the address of " + tunnel.row.name; onClicked: card.tunnels.copy(tunnel.key) }
                    QQC2.Button { objectName: "tunnelTell"; visible: tunnel.row.live; text: "Tell an agent\u2026"; Accessible.name: "Tell an agent about " + tunnel.row.name; onClicked: picker.ask((session) => card.tunnels.tell(tunnel.key, session)) }
                    QQC2.Button { objectName: "tunnelAgain"; visible: tunnel.row.earlier || tunnel.row.state === "lost"; text: "Open again"; Accessible.name: "Open " + tunnel.row.name + " again"; onClicked: card.tunnels.reopen(tunnel.key) }
                    QQC2.Button { objectName: "tunnelClose"; visible: !tunnel.row.earlier; text: "Close"; Accessible.name: "Close " + tunnel.row.name; onClicked: card.tunnels.close(tunnel.key) }
                    QQC2.Button { objectName: "tunnelForget"; visible: tunnel.row.earlier; text: "Forget"; Accessible.name: "Forget " + tunnel.row.name; onClicked: card.tunnels.forget(tunnel.key) }
                }
            }
        }
    }
    AgentPicker { id: picker }
}
