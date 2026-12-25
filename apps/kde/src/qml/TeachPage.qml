import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "What agents should know: PROJECT" (app.teach): what the owner said more than once, and the line for the files.
Rectangle {
    id: page
    color: Look.page
    readonly property var view: app.teach.view
    readonly property var entries: view.entries || []
    readonly property var refused: view.refused || []
    property bool showRefused: false
    property string editing: "" // the entry whose line is being changed
    readonly property string project: view.project || ""
    onProjectChanged: { showRefused = false; editing = "" }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            objectName: "teachHeader"
            titleName: "teachTitle"
            title: "What agents should know: " + (page.view.name || "")
            sub: "What you said more than once, and the line for the files"
            QQC2.BusyIndicator { visible: page.view.state === "looking"; running: visible; implicitWidth: Look.control; implicitHeight: implicitWidth }
            ActionButton {
                objectName: "teachLook"
                text: "Look again"
                icon.name: "view-refresh"
                enabled: page.view.state !== "looking"
                onClicked: app.teach.lookAgain()
            }
            ActionButton {
                id: menuButton
                objectName: "teachMenuButton"
                kind: "ghost"
                icon.name: "overflow-menu"
                tip: "More"
                onClicked: more.popup(menuButton, 0, height)
                QQC2.Menu {
                    id: more
                    QQC2.MenuItem {
                        objectName: "teachShowRefused"
                        text: page.showRefused ? "Hide refused" : "Show refused"
                        onTriggered: page.showRefused = !page.showRefused
                    }
                }
            }
        }
        PageBody {
            Layout.fillWidth: true
            Layout.fillHeight: true
            ColumnLayout {
                id: column
                Layout.fillWidth: true
                spacing: Look.m

                Words {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    quiet: true
                    small: true
                    text: "Conversations are read on this computer; the short messages chosen go, through your own login, to the provider that already has them."
                }
                Words {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: "You said this more than once \u00b7 last " + (page.view.days || 30) + " days"
                          + (page.view.looked ? " \u00b7 looked " + page.view.looked : "")
                    font.weight: Font.DemiBold
                }
                Kirigami.InlineMessage {
                    objectName: "teachProblem"
                    Layout.fillWidth: true
                    visible: (page.view.problem || "") !== ""
                    type: Kirigami.MessageType.Error
                    text: app.plainText(page.view.problem || "")
                }
                Repeater {
                    model: page.view.notes || []
                    Words { required property string modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; text: modelData; quiet: true }
                }
                Words {
                    objectName: "teachEmpty"
                    visible: page.entries.length === 0
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    quiet: true
                    // Nothing was loaded and there is a problem: the load failed, so nothing is looking any more.
                    text: page.view.state === "failed" || (!page.view.loaded && !!page.view.problem) ? "The last look did not work."
                        : !page.view.loaded || page.view.state === "looking" ? "Looking\u2026" : "Nothing you said more than once."
                }

                Repeater {
                    // By count, so that a card and the line being typed in it stay while the view is read again.
                    model: page.entries.length
                    Rectangle {
                        id: card
                        required property int index
                        readonly property var entry: page.entries[index] || ({})
                        readonly property bool open: entry.state === "open"
                        readonly property bool editing: open && page.editing === entry.id
                        objectName: "teachEntry_" + index
                        Layout.fillWidth: true
                        implicitHeight: inner.implicitHeight + Look.l * 2
                        radius: Look.cardRadius
                        color: Look.card
                        border.color: Look.line
                        ColumnLayout {
                            id: inner
                            x: Look.l
                            y: Look.l
                            width: parent.width - Look.l * 2
                            spacing: Look.s
                            RowLayout {
                                Words {
                                    objectName: "teachSaid_" + card.index
                                    Layout.fillWidth: true
                                    wrapMode: Text.Wrap
                                    text: "\u201c" + (card.entry.said || "") + "\u201d"
                                }
                                Words { text: card.entry.agents || ""; quiet: true; small: true; Layout.alignment: Qt.AlignTop }
                            }
                            Words {
                                objectName: "teachLine_" + card.index
                                visible: !card.editing
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                text: "+ " + (card.entry.line || "")
                                font.family: "monospace"
                            }
                            EntryField {
                                objectName: "teachEdit_" + card.index
                                visible: card.editing
                                Layout.fillWidth: true
                                maximumLength: 200
                                mono: true
                                Accessible.name: "Line for the files"
                                property string of: ""
                                function fill() { if (card.editing && of !== card.entry.id) { of = card.entry.id; text = card.entry.line } if (!card.editing) of = "" }
                                onVisibleChanged: fill()
                                Component.onCompleted: fill()
                                onTextEdited: app.teach.setLine(page.project, of, text)
                            }
                            Words {
                                objectName: "teachState_" + card.index
                                visible: text !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                text: card.entry.words || ""
                                font.weight: Font.DemiBold
                            }
                            Words {
                                visible: card.entry.state === "pull_request" || card.entry.state === "branch"
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                quiet: true
                                text: "Agents started after the merge know the line."
                            }
                            Kirigami.InlineMessage {
                                objectName: "teachError_" + card.index
                                Layout.fillWidth: true
                                visible: (card.entry.error || "") !== ""
                                type: Kirigami.MessageType.Error
                                text: app.plainText(card.entry.error || "")
                            }
                            Flow {
                                Layout.fillWidth: true
                                spacing: Look.s
                                ActionButton {
                                    kind: "primary"
                                    objectName: "teachAdd_" + card.index
                                    visible: card.open
                                    enabled: !card.entry.busy && (card.entry.line || "").trim() !== ""
                                    text: card.entry.busy ? "Adding\u2026" : "Add to CLAUDE.md and AGENTS.md"
                                    onClicked: app.teach.add(card.entry.id)
                                }
                                ActionButton {
                                    objectName: "teachEditButton_" + card.index
                                    visible: card.open && !card.editing
                                    enabled: !card.entry.busy
                                    text: "Edit"
                                    onClicked: page.editing = card.entry.id
                                }
                                ActionButton {
                                    objectName: "teachNo_" + card.index
                                    visible: card.open
                                    enabled: !card.entry.busy
                                    text: "No"
                                    kind: "ghost"
                                    onClicked: app.teach.refuse(card.entry.id)
                                }
                                ActionButton {
                                    visible: (card.entry.pullUrl || "") !== ""
                                    text: "Open pull request"
                                    icon.name: "internet-services"
                                    kind: "ghost"
                                    onClicked: app.openWebLink(card.entry.pullUrl)
                                }
                            }
                        }
                    }
                }

                ColumnLayout {
                    visible: page.showRefused
                    Layout.fillWidth: true
                    Words { text: "Refused"; font.pixelSize: Look.size(15); font.weight: Font.DemiBold }
                    Words { visible: page.refused.length === 0; text: "Nothing was refused."; quiet: true }
                    Repeater {
                        model: page.refused.length
                        RowLayout {
                            id: gone
                            required property int index
                            readonly property var entry: page.refused[index] || ({})
                            Layout.fillWidth: true
                            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; text: gone.entry.line || "" }
                            ActionButton {
                                objectName: "teachAgain_" + gone.index
                                text: "Propose again"
                                enabled: !gone.entry.busy
                                onClicked: app.teach.refuse(gone.entry.id, true)
                            }
                        }
                    }
                }
            }
        }
    }
}
