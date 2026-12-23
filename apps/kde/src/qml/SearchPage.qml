import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Search old work": the Claude Code and Codex conversations of this computer (app.search).
/// What was said is outside text: shown only as the escaped rich text that app.search makes.
Item {
    id: page
    objectName: "searchPage"
    signal openAgent(string id)

    readonly property var search: app.search
    readonly property var conversation: search.conversation
    readonly property bool reading: conversation.open === true
    readonly property bool listShown: visible && !reading
    onListShownChanged: search.setListShown(listShown)
    onVisibleChanged: if (visible) { search.loadStatus(); if (!reading) words.forceActiveFocus() }

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        visible: !page.search.supported
        text: "Search needs a newer Switchyard Core"
    }

    // ---- the results ----
    ColumnLayout {
        anchors.fill: parent
        visible: page.search.supported && !page.reading
        spacing: 0
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            Kirigami.SearchField {
                id: words
                objectName: "searchWords"
                Layout.fillWidth: true
                placeholderText: "Words that were said"
                autoAccept: false
                text: page.search.words
                onTextChanged: page.search.words = text
            }
            Flow {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                QQC2.ComboBox {
                    objectName: "searchProject"
                    model: ["All projects"].concat(page.search.projects)
                    currentIndex: Math.max(0, page.search.projects.indexOf(page.search.project) + 1)
                    onActivated: page.search.project = currentIndex === 0 ? "" : currentText
                }
                QQC2.ComboBox {
                    objectName: "searchAgent"
                    model: ["Claude and Codex", "Claude Code", "Codex"]
                    onActivated: page.search.agent = ["", "claude", "codex"][currentIndex]
                }
                QQC2.ComboBox {
                    objectName: "searchHost"
                    visible: app.hostNames.length > 1
                    model: ["Any computer"].concat(app.hostNames)
                    onActivated: page.search.host = currentIndex === 0 ? "" : currentText
                }
                QQC2.ComboBox {
                    objectName: "searchTime"
                    model: ["Any time", "Past week", "Past month", "Past year"]
                    onActivated: page.search.days = [0, 7, 31, 365][currentIndex]
                }
                QQC2.CheckBox {
                    objectName: "searchOutput"
                    text: "Also in commands and output"
                    checked: page.search.inOutput
                    onToggled: page.search.inOutput = checked
                }
                QQC2.BusyIndicator { visible: page.search.searching; implicitHeight: Kirigami.Units.gridUnit * 1.6; implicitWidth: implicitHeight }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        ListView {
            id: results
            objectName: "searchResults"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: Kirigami.Units.smallSpacing * 2
            topMargin: Kirigami.Units.largeSpacing
            bottomMargin: Kirigami.Units.largeSpacing
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            model: page.search.results
            header: ColumnLayout {
                width: results.width
                Repeater {
                    model: [
                        page.search.problem,
                        page.search.answered && page.search.notSearched !== "" ? "Only this computer is searched. Not searched: " + page.search.notSearched + "." : "",
                        page.search.answered && page.search.hits.length === 0 && !page.search.searching ? "Nothing has all of these words." : "",
                        page.search.words.trim() === "" ? "Finds what was said in Claude Code and Codex conversations on this computer, also in those started outside Switchyard." : ""
                    ].filter(line => line !== "")
                    QQC2.Label {
                        required property string modelData
                        Layout.fillWidth: true
                        Layout.leftMargin: Kirigami.Units.largeSpacing
                        Layout.rightMargin: Kirigami.Units.largeSpacing
                        Layout.bottomMargin: Kirigami.Units.smallSpacing
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        opacity: 0.75
                        text: modelData
                    }
                }
            }
            delegate: Item {
                id: row
                required property var hit
                width: results.width
                implicitHeight: card.implicitHeight
                Rectangle {
                    id: card
                    x: Kirigami.Units.largeSpacing
                    width: Math.min(parent.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 52)
                    implicitHeight: body.implicitHeight + Kirigami.Units.largeSpacing * 2
                    radius: Kirigami.Units.cornerRadius
                    color: Qt.alpha(Kirigami.Theme.textColor, 0.05)
                    ColumnLayout {
                        id: body
                        x: Kirigami.Units.largeSpacing
                        y: Kirigami.Units.largeSpacing
                        width: parent.width - Kirigami.Units.largeSpacing * 2
                        QQC2.Label {
                            objectName: "hitTitle_" + row.hit.key
                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            text: row.hit.title
                            font.bold: true
                            elide: Text.ElideRight
                            horizontalAlignment: row.hit.rtl ? Text.AlignRight : Text.AlignLeft
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            text: row.hit.about
                            opacity: 0.6
                            font: Kirigami.Theme.smallFont
                            elide: Text.ElideRight
                            horizontalAlignment: row.hit.rtl ? Text.AlignRight : Text.AlignLeft
                        }
                        Repeater {
                            model: row.hit.lines
                            Text {
                                required property var modelData
                                Layout.fillWidth: true
                                textFormat: Text.RichText // escaped by app.search
                                wrapMode: Text.Wrap
                                maximumLineCount: 2
                                clip: true
                                Layout.maximumHeight: Kirigami.Units.gridUnit * 2.6
                                color: Kirigami.Theme.textColor
                                text: modelData.html
                                horizontalAlignment: modelData.rtl ? Text.AlignRight : Text.AlignLeft
                            }
                        }
                        RowLayout {
                            QQC2.Button {
                                objectName: "read_" + row.hit.key
                                text: "Read conversation"
                                icon.name: "document-preview"
                                onClicked: page.search.read(row.hit.key, row.hit.message)
                            }
                            ContinueButtons {
                                key: row.hit.key
                                sessionId: row.hit.sessionId
                                gone: row.hit.gone
                                folderExists: row.hit.folderExists
                                folder: row.hit.folder
                                onOpenAgent: (id) => page.openAgent(id)
                            }
                        }
                    }
                }
            }
            footer: Item {
                width: results.width
                implicitHeight: page.search.more ? more.implicitHeight + Kirigami.Units.largeSpacing : 0
                QQC2.Button {
                    id: more
                    visible: page.search.more
                    x: Kirigami.Units.largeSpacing
                    y: Kirigami.Units.largeSpacing
                    text: "More results"
                    enabled: !page.search.searching
                    onClicked: page.search.moreResults()
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            QQC2.ProgressBar { visible: page.search.indexing; value: page.search.progress; implicitWidth: Kirigami.Units.gridUnit * 8 }
            QQC2.Label { objectName: "searchIndexLine"; Layout.fillWidth: true; textFormat: Text.PlainText; text: page.search.indexLine; opacity: 0.7; font: Kirigami.Theme.smallFont; elide: Text.ElideRight }
            QQC2.Button { objectName: "searchDeleteIndex"; flat: true; text: "Delete the index\u2026"; onClicked: deleteIndex.open() }
        }
    }
    SearchIndexDialog { id: deleteIndex }

    // ---- one conversation ----
    ColumnLayout {
        anchors.fill: parent
        visible: page.search.supported && page.reading
        spacing: 0
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            RowLayout {
                QQC2.Button { objectName: "searchBack"; text: "Results"; icon.name: "go-previous"; onClicked: page.search.closeConversation() }
                Item { Layout.fillWidth: true }
                QQC2.Label { objectName: "matchLabel"; visible: page.search.match > 0; text: "Match " + page.search.match + " of " + page.search.matchCount; opacity: 0.7 }
                QQC2.ToolButton {
                    objectName: "matchPrevious"
                    visible: page.search.match > 0
                    enabled: page.search.match > 1
                    icon.name: "go-up"
                    text: "Previous match"
                    display: QQC2.AbstractButton.IconOnly
                    onClicked: page.search.step(-1)
                }
                QQC2.ToolButton {
                    objectName: "matchNext"
                    visible: page.search.match > 0
                    enabled: page.search.match < page.search.matchCount
                    icon.name: "go-down"
                    text: "Next match"
                    display: QQC2.AbstractButton.IconOnly
                    onClicked: page.search.step(1)
                }
                ContinueButtons {
                    key: page.conversation.key || ""
                    sessionId: page.conversation.sessionId || ""
                    gone: page.conversation.gone === true
                    folderExists: page.conversation.folderExists === true
                    folder: page.conversation.folder || ""
                    onOpenAgent: (id) => page.openAgent(id)
                }
            }
            Kirigami.Heading { level: 3; Layout.fillWidth: true; textFormat: Text.PlainText; text: page.conversation.title || ""; wrapMode: Text.Wrap; maximumLineCount: 2; horizontalAlignment: page.conversation.rtl ? Text.AlignRight : Text.AlignLeft }
            QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: page.conversation.about || ""; font.family: "monospace"; opacity: 0.6; elide: Text.ElideMiddle }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: page.search.problem !== ""; type: Kirigami.MessageType.Warning; text: app.plainText(page.search.problem) }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        ListView {
            id: messages
            objectName: "conversationList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: Kirigami.Units.smallSpacing * 2
            topMargin: Kirigami.Units.largeSpacing
            bottomMargin: Kirigami.Units.largeSpacing
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            model: page.search.messages
            Connections {
                target: page.search
                function onScrollTo(row) { Qt.callLater(() => { messages.forceLayout(); messages.positionViewAtIndex(row, ListView.Center) }) }
            }
            header: Item {
                width: messages.width
                implicitHeight: page.conversation.earlier === true ? earlier.implicitHeight + Kirigami.Units.largeSpacing : 0
                QQC2.Button { id: earlier; objectName: "searchEarlier"; visible: page.conversation.earlier === true; anchors.horizontalCenter: parent.horizontalCenter; text: "Earlier"; onClicked: page.search.earlier() }
            }
            footer: Item {
                width: messages.width
                implicitHeight: page.conversation.later === true ? later.implicitHeight + Kirigami.Units.largeSpacing : 0
                QQC2.Button { id: later; objectName: "searchLater"; visible: page.conversation.later === true; anchors.horizontalCenter: parent.horizontalCenter; y: Kirigami.Units.largeSpacing; text: "Later"; onClicked: page.search.later() }
            }
            delegate: Item {
                id: message
                required property int n
                required property string kind
                required property string html
                required property bool rtl
                required property bool cut
                required property string at
                readonly property bool machine: kind === "command" || kind === "output"
                readonly property bool current: page.search.current === n
                objectName: "message_" + n
                width: messages.width
                implicitHeight: box.implicitHeight
                Rectangle {
                    id: box
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: Math.min(parent.width - Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 52)
                    implicitHeight: body.implicitHeight + Kirigami.Units.largeSpacing * 2
                    radius: Kirigami.Units.cornerRadius
                    color: message.kind === "owner" ? Qt.alpha(Kirigami.Theme.textColor, 0.06) : "transparent"
                    border.width: message.current ? 2 : 0
                    border.color: Brand.signalOrange
                    ColumnLayout {
                        id: body
                        x: Kirigami.Units.largeSpacing
                        y: Kirigami.Units.largeSpacing
                        width: parent.width - Kirigami.Units.largeSpacing * 2
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Label {
                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            text: (message.kind === "owner" ? "You" : message.kind === "command" ? "Command" : message.kind === "output" ? "Output" : page.conversation.agent || "Agent")
                                  + (message.at !== "" ? " \u00b7 " + message.at : "")
                            font: Kirigami.Theme.smallFont
                            opacity: 0.65
                            horizontalAlignment: message.rtl ? Text.AlignRight : Text.AlignLeft
                        }
                        TextEdit {
                            objectName: "messageText_" + message.n
                            Layout.fillWidth: true
                            readOnly: true
                            selectByMouse: true
                            textFormat: TextEdit.RichText // escaped by app.search
                            wrapMode: TextEdit.Wrap
                            color: Kirigami.Theme.textColor
                            selectionColor: Kirigami.Theme.highlightColor
                            selectedTextColor: Kirigami.Theme.highlightedTextColor
                            font.family: message.machine ? "monospace" : Kirigami.Theme.defaultFont.family
                            font.pointSize: Kirigami.Theme.defaultFont.pointSize
                            text: message.html
                        }
                        QQC2.Label { visible: message.cut; text: "The rest of this message is not kept in the index."; opacity: 0.65; font: Kirigami.Theme.smallFont }
                    }
                }
            }
        }
    }
    Shortcut { enabled: page.visible && page.reading; sequences: ["Escape"]; onActivated: page.search.closeConversation() }
    Shortcut { enabled: page.visible && page.reading; sequences: ["F3", "Ctrl+G"]; onActivated: page.search.step(1) }
    Shortcut { enabled: page.visible && page.reading; sequences: ["Shift+F3", "Ctrl+Shift+G"]; onActivated: page.search.step(-1) }
}
