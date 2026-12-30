import QtQuick
import QtQuick.Layouts

/// One server or database of an agent: its name, where it goes, how it is, the key to compare, and what can be asked of it.
Rectangle {
    id: card
    required property var row
    required property string key
    /// Whose list it is: the agent's (`app.servers`) or the one of Settings (`app.connections`).
    property var ctl: app.servers
    property bool finished: false
    property bool usable: false
    property bool hasRdpProgram: false
    signal editAsked()
    signal removeAsked()
    /// A changed key is accepted only after both were shown again.
    signal changeAsked(string fingerprint)

    // Accept waits a moment after a key appears or changes: a click meant for what stood there before accepts nothing.
    readonly property string offered: row.offered
    property bool settled: false
    onOfferedChanged: hold()
    Component.onCompleted: hold()
    function hold() {
        settled = false
        settle.restart()
    }
    Timer { id: settle; interval: 1000; onTriggered: card.settled = true }

    readonly property bool rdp: row.rdp === true
    readonly property bool certificate: row.offeredType === "Certificate"
    readonly property bool waiting: row.busy === true
    /// Saved in Settings and lent to the agent: it is changed there.
    readonly property bool lent: row.lent === true

    objectName: "server_" + key
    implicitHeight: column.implicitHeight + Look.m * 2
    radius: Look.cardRadius
    color: Look.card
    border.color: Look.line
    Accessible.role: Accessible.Grouping
    Accessible.name: row.name

    component Line: Words { Layout.fillWidth: true; wrapMode: Text.Wrap; visible: text !== "" }
    // A fingerprint is compared by eye and may be copied: whole, on as many lines as it takes.
    component Print: ColumnLayout {
        id: sheet
        property string label
        property string type
        property alias value: digits.text
        property alias valueName: digits.objectName
        Layout.fillWidth: true
        spacing: 0
        Words { Layout.fillWidth: true; wrapMode: Text.Wrap; small: true; quiet: true; text: sheet.label + " \u00b7 " + sheet.type }
        TextEdit {
            id: digits
            Layout.fillWidth: true
            readOnly: true
            selectByMouse: true
            persistentSelection: false
            activeFocusOnTab: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.WrapAnywhere
            color: Look.ink
            selectionColor: Brand.signalOrange
            selectedTextColor: Brand.carbon
            font.family: "monospace"
            font.pixelSize: Look.size(13)
            font.underline: activeFocus
            Accessible.name: sheet.label + ", " + sheet.type + ": " + text
        }
    }

    ColumnLayout {
        id: column
        x: Look.m
        y: Look.m
        width: parent.width - Look.m * 2
        spacing: Look.xs

        RowLayout {
            Layout.fillWidth: true
            spacing: Look.s
            Words {
                id: name
                objectName: "serverName-" + card.key
                Layout.fillWidth: true
                Layout.preferredWidth: Math.ceil(implicitWidth)
                Layout.maximumWidth: Math.ceil(implicitWidth)
                Layout.minimumWidth: 0
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                font.weight: Font.DemiBold
                text: card.row.name
            }
            ToneChip { objectName: "serverProtocol-" + card.key; text: card.row.protocolLabel; Layout.alignment: Qt.AlignTop }
            Item { Layout.fillWidth: true; Layout.preferredWidth: 0 }
            Words {
                objectName: "serverState-" + card.key
                Layout.alignment: Qt.AlignTop
                // How it was when the agent ended says nothing any more.
                visible: !card.finished
                color: Look.toneInk(card.row.tone)
                font.weight: Font.DemiBold
                text: card.row.words
            }
        }
        Line { objectName: "serverTarget-" + card.key; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; quiet: true; text: card.row.target }
        // A database: the way there and its limits.
        Line { objectName: "serverSecond-" + card.key; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; quiet: true; small: true; text: card.row.second }
        Line { objectName: "serverProblem-" + card.key; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; text: card.row.problem; color: card.row.keyChanged ? Look.toneInk("bad") : Look.ink; visible: !card.finished && text !== "" }

        ColumnLayout {
            visible: !card.finished && !card.lent && card.row.offered !== ""
            Layout.fillWidth: true
            Layout.topMargin: Look.xs
            spacing: Look.s
            Print {
                visible: card.row.accepted !== ""
                label: "Accepted before"
                type: card.row.acceptedType
                value: card.row.accepted
                valueName: "serverAccepted-" + card.key
            }
            Print {
                label: card.row.keyChanged ? "The server shows now" : "The server shows"
                type: card.row.offeredType
                value: card.row.offered
                valueName: "serverOffered-" + card.key
            }
            Line {
                quiet: true
                text: card.certificate ? "Compare it with the server's certificate, then accept it." : "Compare it with the key on the server, then accept it."
            }
        }
        Line { objectName: "serverLent-" + card.key; visible: card.lent; quiet: true; small: true; text: "Saved in Settings, Connections. Change it there." }
        Line { objectName: "serverNote-" + card.key; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; color: Look.toneInk("bad"); text: card.row.note }
        Line {
            objectName: "serverNoRdp-" + card.key
            visible: card.rdp && !card.finished && !card.hasRdpProgram
            color: Look.toneInk("attention")
            text: "No RDP program was found. Install FreeRDP."
        }
        TextEdit {
            objectName: "serverInstall-" + card.key
            visible: card.rdp && !card.finished && !card.hasRdpProgram
            Layout.fillWidth: true
            readOnly: true
            selectByMouse: true
            activeFocusOnTab: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            text: "sudo apt install freerdp3-x11"
            color: Look.ink
            selectionColor: Brand.signalOrange
            selectedTextColor: Brand.carbon
            font.family: "monospace"
            font.pixelSize: Look.size(13)
            font.underline: activeFocus
            Accessible.name: "Command to install FreeRDP: " + text
        }

        // At the right, and on a second line where one is too narrow; Tab goes through them as they are read.
        Flow {
            id: actions
            visible: !card.finished && !card.lent
            Layout.alignment: Qt.AlignRight
            Layout.fillWidth: true
            Layout.maximumWidth: needed
            Layout.topMargin: Look.xs
            spacing: Look.s
            /// The width of all of them on one line.
            readonly property real needed: {
                let sum = 0
                for (let i = 0; i < children.length; ++i)
                    if (children[i].visible) sum += children[i].implicitWidth + (sum > 0 ? spacing : 0)
                return Math.ceil(sum)
            }
            ActionButton {
                objectName: "serverAccept-" + card.key
                visible: card.row.offered !== ""
                enabled: !card.waiting && card.settled
                text: card.row.accept
                Accessible.name: text + " of " + card.row.name
                /// The key that stood there when the button went down.
                property string seen: ""
                onPressed: seen = card.row.offered
                onCanceled: seen = ""
                onClicked: {
                    const fingerprint = seen || card.row.offered
                    seen = ""
                    if (card.row.keyChanged) card.changeAsked(fingerprint)
                    else card.ctl.acceptKey(card.key, fingerprint)
                }
            }
            ActionButton {
                objectName: "serverOpen-" + card.key
                visible: card.rdp
                enabled: card.usable && card.hasRdpProgram && !card.waiting && card.row.opening !== true
                text: card.row.opening ? "Opening\u2026" : "Open"
                Accessible.name: "Open the desktop of " + card.row.name
                onClicked: card.ctl.open(card.key)
            }
            ActionButton {
                objectName: "serverTry-" + card.key
                visible: card.row.known === true
                enabled: card.usable && !card.waiting
                text: "Try"
                Accessible.name: "Try " + card.row.name
                onClicked: card.ctl.tryServer(card.key)
            }
            ActionButton {
                objectName: "serverEdit-" + card.key
                visible: card.row.known === true
                enabled: !card.waiting
                text: "Edit"
                Accessible.name: "Edit " + card.row.name
                onClicked: card.editAsked()
            }
            ActionButton {
                objectName: "serverRemove-" + card.key
                enabled: !card.waiting
                text: "Remove"
                Accessible.name: "Remove " + card.row.name
                onClicked: card.removeAsked()
            }
        }
    }
}
