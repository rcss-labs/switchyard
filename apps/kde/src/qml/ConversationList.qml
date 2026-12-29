import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// The messages of one conversation, with "Earlier" above and "Later" below them: what "Search old work" reads, and what
/// the paused tab of an engine shows. What was said is outside text: the model hands it over escaped.
ListView {
    id: list
    property string agentName
    property real columnWidth
    /// The number of the message that is marked; below 0 none.
    property int current: -1
    property bool earlier: false
    property bool later: false
    property string earlierName
    property string laterName
    property string cutNote
    /// Commands and output show their first line until they are opened.
    property bool folding: false
    property var opened: ({})
    signal earlierAsked()
    signal laterAsked()

    function toggle(n) {
        const next = Object.assign({}, opened)
        next[n] = !next[n]
        opened = next
    }

    clip: true
    spacing: Look.m
    topMargin: Look.l
    bottomMargin: Look.l
    boundsBehavior: Flickable.StopAtBounds
    QQC2.ScrollBar.vertical: ThinBar {}
    header: Item {
        width: list.width
        implicitHeight: list.earlier ? above.implicitHeight + Look.m : 0
        ActionButton { id: above; objectName: list.earlierName; visible: list.earlier; anchors.horizontalCenter: parent.horizontalCenter; text: "Earlier"; onClicked: list.earlierAsked() }
    }
    footer: Item {
        width: list.width
        implicitHeight: list.later ? below.implicitHeight + Look.m : 0
        ActionButton { id: below; objectName: list.laterName; visible: list.later; anchors.horizontalCenter: parent.horizontalCenter; y: Look.m; text: "Later"; onClicked: list.laterAsked() }
    }
    delegate: Item {
        id: message
        required property int n
        required property string kind
        required property string html
        required property string first
        required property bool rtl
        required property bool cut
        required property string at
        readonly property bool machine: kind === "command" || kind === "output"
        readonly property bool foldable: list.folding && machine
        readonly property bool folded: foldable && !list.opened[n]
        readonly property string who: (kind === "owner" ? "You" : kind === "command" ? "Command" : kind === "output" ? "Output" : list.agentName || "Agent")
                                      + (at !== "" ? " \u00b7 " + at : "")
        objectName: "message_" + n
        width: list.width
        implicitHeight: box.implicitHeight
        Rectangle {
            id: box
            anchors.horizontalCenter: parent.horizontalCenter
            width: list.columnWidth
            implicitHeight: body.implicitHeight + Look.l * 2
            radius: Look.cardRadius
            color: message.kind === "owner" ? Look.side : "transparent"
            border.width: list.current === message.n ? 2 : 0
            border.color: Brand.signalOrange
            ColumnLayout {
                id: body
                x: Look.l
                y: Look.l
                width: parent.width - Look.l * 2
                spacing: Look.xs
                Words {
                    visible: !message.foldable
                    Layout.fillWidth: true
                    text: message.who
                    small: true
                    quiet: true
                    horizontalAlignment: message.rtl ? Text.AlignRight : Text.AlignLeft
                }
                T.AbstractButton {
                    id: fold
                    objectName: "fold_" + message.n
                    visible: message.foldable
                    Layout.fillWidth: true
                    implicitHeight: lines.implicitHeight
                    focusPolicy: Qt.StrongFocus
                    Accessible.role: Accessible.Button
                    Accessible.name: message.who + (message.folded ? ", folded: " + message.first : ", open")
                    onClicked: list.toggle(message.n)
                    contentItem: ColumnLayout {
                        id: lines
                        spacing: Look.xs
                        RowLayout {
                            spacing: Look.xs
                            Glyph { source: message.folded ? "arrow-right" : "arrow-down"; size: 12 }
                            Words { Layout.fillWidth: true; text: message.who; small: true; quiet: true }
                        }
                        Words {
                            objectName: "firstLine_" + message.n
                            visible: message.folded
                            Layout.fillWidth: true
                            text: message.first
                            font.family: "monospace"
                        }
                    }
                    background: Rectangle { anchors.margins: -Look.xs; anchors.fill: parent; radius: Look.radius; color: "transparent"; border.width: fold.visualFocus ? 2 : 0; border.color: Look.focus }
                }
                TextEdit {
                    objectName: "messageText_" + message.n
                    visible: !message.folded
                    Layout.fillWidth: true
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.RichText // escaped by the model
                    wrapMode: TextEdit.Wrap
                    color: Look.ink
                    selectionColor: Brand.signalOrange
                    selectedTextColor: Brand.carbon
                    font.family: message.machine ? "monospace" : Application.font.family
                    font.pixelSize: Look.text
                    text: message.html
                }
                Words { visible: message.cut && !message.folded; text: list.cutNote; quiet: true; small: true }
            }
        }
    }
}
