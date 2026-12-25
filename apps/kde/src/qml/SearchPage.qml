import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Search old work": the Claude Code and Codex conversations of this computer (app.search).
/// What was said is outside text: shown only as the escaped rich text that app.search makes.
Rectangle {
    id: page
    objectName: "searchPage"
    color: Look.page
    signal openAgent(string id)

    readonly property var search: app.search
    readonly property var conversation: search.conversation
    readonly property bool reading: conversation.open === true
    readonly property bool listShown: visible && !reading
    onListShownChanged: search.setListShown(listShown)
    onVisibleChanged: if (visible) { search.loadStatus(); if (!reading) words.forceActiveFocus() }

    /// The reading column: results and messages.
    readonly property real columnWidth: Math.max(0, Math.min(760, width - Look.xl * 2))

    EmptyNote {
        anchors.centerIn: parent
        width: page.columnWidth
        visible: !page.search.supported
        title: "Search needs a newer Switchyard Core"
    }

    // ---- the results ----
    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Look.header
        visible: page.search.supported && !page.reading
        spacing: 0
        ColumnLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: page.columnWidth
            Layout.maximumWidth: page.columnWidth
            Layout.topMargin: Look.l
            Layout.bottomMargin: Look.m
            spacing: Look.s
            SearchBox {
                id: words
                objectName: "searchWords"
                Layout.fillWidth: true
                placeholderText: "Words that were said"
                Accessible.name: placeholderText
                text: page.search.words
                onTextChanged: page.search.words = text
            }
            Flow {
                Layout.fillWidth: true
                spacing: Look.s
                Dropdown {
                    objectName: "searchProject"
                    Accessible.name: "Project"
                    model: ["All projects"].concat(page.search.projects)
                    currentIndex: Math.max(0, page.search.projects.indexOf(page.search.project) + 1)
                    onActivated: page.search.project = currentIndex === 0 ? "" : currentText
                }
                Dropdown {
                    objectName: "searchAgent"
                    Accessible.name: "Tool"
                    model: ["Claude and Codex", "Claude Code", "Codex"]
                    onActivated: page.search.agent = ["", "claude", "codex"][currentIndex]
                }
                Dropdown {
                    objectName: "searchHost"
                    Accessible.name: "Computer"
                    visible: app.hostNames.length > 1
                    model: ["Any computer"].concat(app.hostNames)
                    onActivated: page.search.host = currentIndex === 0 ? "" : currentText
                }
                Dropdown {
                    objectName: "searchTime"
                    Accessible.name: "Time"
                    implicitWidth: 150
                    model: ["Any time", "Past week", "Past month", "Past year"]
                    onActivated: page.search.days = [0, 7, 31, 365][currentIndex]
                }
                ToggleOption {
                    objectName: "searchOutput"
                    text: "Also in commands and output"
                    checked: page.search.inOutput
                    onToggled: page.search.inOutput = checked
                }
                QQC2.BusyIndicator { visible: page.search.searching; implicitHeight: Look.control; implicitWidth: implicitHeight }
            }
        }
        ListView {
            id: results
            objectName: "searchResults"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: Look.m
            topMargin: Look.xs
            bottomMargin: Look.l
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
            model: page.search.results
            header: Item {
                width: results.width
                implicitHeight: lines.implicitHeight > 0 ? lines.implicitHeight + Look.m : 0
                ColumnLayout {
                    id: lines
                    x: (parent.width - width) / 2
                    width: page.columnWidth
                    spacing: Look.s
                    Repeater {
                        model: [
                            page.search.problem,
                            page.search.answered && page.search.notSearched !== "" ? "Only this computer is searched. Not searched: " + page.search.notSearched + "." : "",
                            page.search.answered && page.search.hits.length === 0 && !page.search.searching ? "Nothing has all of these words." : "",
                            page.search.words.trim() === "" ? "Finds what was said in Claude Code and Codex conversations on this computer, also in those started outside Switchyard." : ""
                        ].filter(line => line !== "")
                        Words {
                            required property string modelData
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            quiet: true
                            text: modelData
                        }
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
                    x: (parent.width - width) / 2
                    width: page.columnWidth
                    implicitHeight: body.implicitHeight + Look.l * 2
                    radius: Look.cardRadius
                    color: Look.card
                    border.color: Look.line
                    ColumnLayout {
                        id: body
                        x: Look.l
                        y: Look.l
                        width: parent.width - Look.l * 2
                        spacing: Look.xs
                        Words {
                            objectName: "hitTitle_" + row.hit.key
                            Layout.fillWidth: true
                            text: row.hit.title
                            font.weight: Font.DemiBold
                            horizontalAlignment: row.hit.rtl ? Text.AlignRight : Text.AlignLeft
                        }
                        Words {
                            Layout.fillWidth: true
                            text: row.hit.about
                            quiet: true
                            small: true
                            horizontalAlignment: row.hit.rtl ? Text.AlignRight : Text.AlignLeft
                        }
                        Repeater {
                            model: row.hit.lines
                            // A TextEdit, not a Text: it says where its lines are, so the cut falls between two of them.
                            TextEdit {
                                required property var modelData
                                objectName: "snippet"
                                Layout.fillWidth: true
                                Layout.preferredHeight: twoLines
                                Layout.maximumHeight: twoLines
                                property real twoLines: contentHeight
                                function measure() {
                                    const first = positionToRectangle(0)
                                    const second = positionToRectangle(positionAt(1, first.y + first.height * 1.5))
                                    twoLines = Math.ceil(Math.min(contentHeight, second.y + second.height))
                                }
                                onContentHeightChanged: measure()
                                onWidthChanged: Qt.callLater(measure)
                                clip: true
                                readOnly: true
                                enabled: false // a preview: the text is read in its conversation
                                activeFocusOnTab: false
                                textFormat: TextEdit.RichText // escaped by app.search
                                wrapMode: TextEdit.Wrap
                                color: Look.ink
                                font.pixelSize: Look.text
                                text: modelData.html
                                horizontalAlignment: modelData.rtl ? TextEdit.AlignRight : TextEdit.AlignLeft
                            }
                        }
                        RowLayout {
                            Layout.topMargin: Look.s
                            spacing: Look.s
                            ActionButton {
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
                implicitHeight: page.search.more ? more.implicitHeight + Look.m : 0
                ActionButton {
                    id: more
                    visible: page.search.more
                    x: (parent.width - page.columnWidth) / 2
                    y: Look.m
                    text: "More results"
                    enabled: !page.search.searching
                    onClicked: page.search.moreResults()
                }
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.m
            Layout.bottomMargin: Look.m
            spacing: Look.m
            QQC2.ProgressBar { visible: page.search.indexing; value: page.search.progress; implicitWidth: Look.size(144) }
            Words { objectName: "searchIndexLine"; Layout.fillWidth: true; text: page.search.indexLine; quiet: true; small: true }
            ActionButton { objectName: "searchDeleteIndex"; kind: "ghost"; text: "Delete the index\u2026"; onClicked: deleteIndex.open() }
        }
    }
    PageHeader {
        objectName: "searchHeader"
        visible: page.search.supported
        anchors { top: parent.top; left: parent.left; right: parent.right }
        title: "Search old work"
        sub: "What was said in Claude Code and Codex conversations"
    }
    SearchIndexDialog { id: deleteIndex }

    // ---- one conversation ----
    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Look.header
        visible: page.search.supported && page.reading
        spacing: 0
        FilterBar {
            ActionButton { objectName: "searchBack"; text: "Results"; icon.name: "go-previous"; onClicked: page.search.closeConversation() }
            Words { objectName: "matchLabel"; visible: page.search.match > 0; height: Look.control; leftPadding: Look.s; verticalAlignment: Text.AlignVCenter; text: "Match " + page.search.match + " of " + page.search.matchCount; quiet: true }
            ActionButton {
                objectName: "matchPrevious"
                visible: page.search.match > 0
                enabled: page.search.match > 1
                kind: "ghost"
                icon.name: "go-up"
                tip: "Previous match"
                onClicked: page.search.step(-1)
            }
            ActionButton {
                objectName: "matchNext"
                visible: page.search.match > 0
                enabled: page.search.match < page.search.matchCount
                kind: "ghost"
                icon.name: "go-down"
                tip: "Next match"
                onClicked: page.search.step(1)
            }
            ContinueButtons {
                height: Look.control
                key: page.conversation.key || ""
                sessionId: page.conversation.sessionId || ""
                gone: page.conversation.gone === true
                folderExists: page.conversation.folderExists === true
                folder: page.conversation.folder || ""
                onOpenAgent: (id) => page.openAgent(id)
            }
        }
        ColumnLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: page.columnWidth
            Layout.maximumWidth: page.columnWidth
            Layout.topMargin: Look.l
            Layout.bottomMargin: Look.s
            spacing: Look.xs
            Words { Layout.fillWidth: true; text: page.conversation.title || ""; font.pixelSize: Look.size(17); font.weight: Font.DemiBold; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; horizontalAlignment: page.conversation.rtl ? Text.AlignRight : Text.AlignLeft }
            Words { Layout.fillWidth: true; text: page.conversation.about || ""; font.family: "monospace"; quiet: true; small: true; elide: Text.ElideMiddle }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: page.search.problem !== ""; type: Kirigami.MessageType.Warning; text: app.plainText(page.search.problem) }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
        ListView {
            id: messages
            objectName: "conversationList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: Look.m
            topMargin: Look.l
            bottomMargin: Look.l
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
            model: page.search.messages
            Connections {
                target: page.search
                function onScrollTo(row) { Qt.callLater(() => { messages.forceLayout(); messages.positionViewAtIndex(row, ListView.Center) }) }
            }
            header: Item {
                width: messages.width
                implicitHeight: page.conversation.earlier === true ? earlier.implicitHeight + Look.m : 0
                ActionButton { id: earlier; objectName: "searchEarlier"; visible: page.conversation.earlier === true; anchors.horizontalCenter: parent.horizontalCenter; text: "Earlier"; onClicked: page.search.earlier() }
            }
            footer: Item {
                width: messages.width
                implicitHeight: page.conversation.later === true ? later.implicitHeight + Look.m : 0
                ActionButton { id: later; objectName: "searchLater"; visible: page.conversation.later === true; anchors.horizontalCenter: parent.horizontalCenter; y: Look.m; text: "Later"; onClicked: page.search.later() }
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
                    width: page.columnWidth
                    implicitHeight: body.implicitHeight + Look.l * 2
                    radius: Look.cardRadius
                    color: message.kind === "owner" ? Look.side : "transparent"
                    border.width: message.current ? 2 : 0
                    border.color: Brand.signalOrange
                    ColumnLayout {
                        id: body
                        x: Look.l
                        y: Look.l
                        width: parent.width - Look.l * 2
                        spacing: Look.xs
                        Words {
                            Layout.fillWidth: true
                            text: (message.kind === "owner" ? "You" : message.kind === "command" ? "Command" : message.kind === "output" ? "Output" : page.conversation.agent || "Agent")
                                  + (message.at !== "" ? " \u00b7 " + message.at : "")
                            small: true
                            quiet: true
                            horizontalAlignment: message.rtl ? Text.AlignRight : Text.AlignLeft
                        }
                        TextEdit {
                            objectName: "messageText_" + message.n
                            Layout.fillWidth: true
                            readOnly: true
                            selectByMouse: true
                            textFormat: TextEdit.RichText // escaped by app.search
                            wrapMode: TextEdit.Wrap
                            color: Look.ink
                            selectionColor: Brand.signalOrange
                            selectedTextColor: Brand.carbon
                            font.family: message.machine ? "monospace" : Application.font.family
                            font.pixelSize: Look.text
                            text: message.html
                        }
                        Words { visible: message.cut; text: "The rest of this message is not kept in the index."; quiet: true; small: true }
                    }
                }
            }
        }
    }
    Shortcut { enabled: page.visible && page.reading; sequences: ["Escape"]; onActivated: page.search.closeConversation() }
    Shortcut { enabled: page.visible && page.reading; sequences: ["F3", "Ctrl+G"]; onActivated: page.search.step(1) }
    Shortcut { enabled: page.visible && page.reading; sequences: ["Shift+F3", "Ctrl+Shift+G"]; onActivated: page.search.step(-1) }
}
