import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "What agents should know: PROJECT" (app.teach): what the owner said more than once, and the line for the files.
Item {
    id: page
    readonly property var view: app.teach.view
    readonly property var entries: view.entries || []
    readonly property var refused: view.refused || []
    property bool showRefused: false
    property string editing: "" // the entry whose line is being changed
    readonly property string project: view.project || ""
    onProjectChanged: { showRefused = false; editing = "" }

    QQC2.ScrollView {
        id: scroller
        anchors.fill: parent
        contentWidth: availableWidth
        Flickable {
            contentHeight: column.implicitHeight + Kirigami.Units.gridUnit * 2
            boundsBehavior: Flickable.StopAtBounds
            ColumnLayout {
                id: column
                x: Kirigami.Units.gridUnit
                y: Kirigami.Units.gridUnit
                width: Math.max(0, Math.min(scroller.availableWidth - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 42))
                spacing: Kirigami.Units.largeSpacing

                RowLayout {
                    Kirigami.Heading {
                        objectName: "teachTitle"
                        level: 2
                        textFormat: Text.PlainText
                        text: "What agents should know: " + (page.view.name || "")
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                    }
                    QQC2.BusyIndicator { visible: page.view.state === "looking"; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                    QQC2.Button {
                        objectName: "teachLook"
                        text: "Look again"
                        icon.name: "view-refresh"
                        enabled: page.view.state !== "looking"
                        onClicked: app.teach.lookAgain()
                    }
                    QQC2.ToolButton {
                        objectName: "teachMenuButton"
                        icon.name: "overflow-menu"
                        display: QQC2.AbstractButton.IconOnly
                        text: "More"
                        onClicked: more.popup(this, 0, height)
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
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    opacity: 0.75
                    font: Kirigami.Theme.smallFont
                    text: "Conversations are read on this computer; the short messages chosen go, through your own login, to the provider that already has them."
                }
                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: "You said this more than once \u00b7 last " + (page.view.days || 30) + " days"
                          + (page.view.looked ? " \u00b7 looked " + page.view.looked : "")
                    font.bold: true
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
                    QQC2.Label { required property string modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: modelData; opacity: 0.75 }
                }
                QQC2.Label {
                    objectName: "teachEmpty"
                    visible: page.entries.length === 0
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    opacity: 0.75
                    text: !page.view.loaded || page.view.state === "looking" ? "Looking\u2026"
                        : page.view.state === "failed" ? "The last look did not work." : "Nothing you said more than once."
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
                        implicitHeight: inner.implicitHeight + Kirigami.Units.largeSpacing * 2
                        radius: Kirigami.Units.cornerRadius
                        color: Qt.alpha(Kirigami.Theme.textColor, 0.045)
                        ColumnLayout {
                            id: inner
                            x: Kirigami.Units.largeSpacing
                            y: Kirigami.Units.largeSpacing
                            width: parent.width - Kirigami.Units.largeSpacing * 2
                            spacing: Kirigami.Units.smallSpacing * 1.5
                            RowLayout {
                                QQC2.Label {
                                    objectName: "teachSaid_" + card.index
                                    Layout.fillWidth: true
                                    wrapMode: Text.Wrap
                                    textFormat: Text.PlainText
                                    text: "\u201c" + (card.entry.said || "") + "\u201d"
                                }
                                QQC2.Label { textFormat: Text.PlainText; text: card.entry.agents || ""; opacity: 0.7; Layout.alignment: Qt.AlignTop }
                            }
                            QQC2.Label {
                                objectName: "teachLine_" + card.index
                                visible: !card.editing
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                text: "+ " + (card.entry.line || "")
                                font.family: "monospace"
                            }
                            QQC2.TextField {
                                objectName: "teachEdit_" + card.index
                                visible: card.editing
                                Layout.fillWidth: true
                                maximumLength: 200
                                font.family: "monospace"
                                Accessible.name: "Line for the files"
                                property string of: ""
                                function fill() { if (card.editing && of !== card.entry.id) { of = card.entry.id; text = card.entry.line } if (!card.editing) of = "" }
                                onVisibleChanged: fill()
                                Component.onCompleted: fill()
                                onTextEdited: app.teach.setLine(page.project, of, text)
                            }
                            QQC2.Label {
                                objectName: "teachState_" + card.index
                                visible: text !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                text: card.entry.words || ""
                                font.bold: true
                            }
                            QQC2.Label {
                                visible: card.entry.state === "pull_request" || card.entry.state === "branch"
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                opacity: 0.75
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
                                spacing: Kirigami.Units.smallSpacing * 2
                                PrimaryButton {
                                    objectName: "teachAdd_" + card.index
                                    visible: card.open
                                    enabled: !card.entry.busy && (card.entry.line || "").trim() !== ""
                                    text: card.entry.busy ? "Adding\u2026" : "Add to CLAUDE.md and AGENTS.md"
                                    onClicked: app.teach.add(card.entry.id)
                                }
                                QQC2.Button {
                                    objectName: "teachEditButton_" + card.index
                                    visible: card.open && !card.editing
                                    enabled: !card.entry.busy
                                    text: "Edit"
                                    onClicked: page.editing = card.entry.id
                                }
                                QQC2.Button {
                                    objectName: "teachNo_" + card.index
                                    visible: card.open
                                    enabled: !card.entry.busy
                                    text: "No"
                                    flat: true
                                    onClicked: app.teach.refuse(card.entry.id)
                                }
                                QQC2.Button {
                                    visible: (card.entry.pullUrl || "") !== ""
                                    text: "Open pull request"
                                    icon.name: "internet-services"
                                    flat: true
                                    onClicked: app.openWebLink(card.entry.pullUrl)
                                }
                            }
                        }
                    }
                }

                ColumnLayout {
                    visible: page.showRefused
                    Layout.fillWidth: true
                    Kirigami.Heading { level: 4; text: "Refused" }
                    QQC2.Label { visible: page.refused.length === 0; textFormat: Text.PlainText; text: "Nothing was refused."; opacity: 0.75 }
                    Repeater {
                        model: page.refused.length
                        RowLayout {
                            id: gone
                            required property int index
                            readonly property var entry: page.refused[index] || ({})
                            Layout.fillWidth: true
                            QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: gone.entry.line || "" }
                            QQC2.Button {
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
