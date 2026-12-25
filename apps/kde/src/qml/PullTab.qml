import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

/// The pull request of an agent: what it waits for, and what can be sent back to the agent (app.pulls).
/// Everything here is from GitHub: shown as plain text or safe Markdown.
ColumnLayout {
    id: tab
    objectName: "pullTab"
    property var agent: ({})
    signal finishRequested()
    spacing: 0

    readonly property var card: app.pulls.revision >= 0 ? app.pulls.card : ({})
    readonly property var checks: card.checks || []
    readonly property var threads: card.threads || []
    // Core is asked only while this panel is there.
    property string watched: ""
    function watch() {
        const id = agent.id || ""
        // A panel that slides away keeps what it showed: the next agent's pull request is not looked at.
        if (id === watched || app.panel !== "pull") return
        if (watched !== "") app.pulls.unwatch(watched)
        watched = id
        if (id !== "") app.pulls.watch(id)
    }
    onAgentChanged: {
        // What a dialog asks is about the agent it was opened for.
        if ((agent.id || "") !== watched) { follow.close(); confirm.close() }
        watch()
    }
    Connections { target: app; function onPanelChanged() { tab.watch() } }
    onWatchedChanged: { checksShown = 50; threadsShown = 50 }
    // Rows are made as they are asked for: a thousand of them take seconds.
    property int checksShown: 50
    property int threadsShown: 50
    Component.onCompleted: watch()
    Component.onDestruction: if (watched !== "") app.pulls.unwatch(watched)

    function stateIcon(state) {
        return state === "failed" ? "dialog-error" : state === "passed" ? "dialog-ok-apply" : state === "running" ? "view-refresh"
             : state === "queued" ? "chronometer" : "dialog-cancel"
    }
    component Warning: Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: true
        type: Kirigami.MessageType.Warning
    }
    component Section: RowLayout {
        property string title
        property int count
        spacing: Look.s
        Words { text: parent.title; font.weight: Font.DemiBold; Accessible.role: Accessible.Heading }
        Words { visible: parent.count > 0; text: parent.count; quiet: true }
        Item { Layout.fillWidth: true }
    }
    component ShowMore: ActionButton {
        property int hidden
        visible: hidden > 0
        kind: "ghost"
        text: "Show more (" + hidden + " hidden)"
    }
    component Open: ActionButton {
        property string url
        visible: url !== ""
        kind: "ghost"
        icon.name: "internet-services"
        tip: "Open in the browser"
        onClicked: app.openWebLink(url)
    }

    QQC2.BusyIndicator { visible: tab.card.known !== true && !tab.card.note; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: Look.l }
    ColumnLayout {
        visible: tab.card.pull !== true && (tab.card.known === true || !!tab.card.note)
        Layout.margins: Look.l
        spacing: Look.m
        Words {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: tab.card.problem || tab.card.note || "No pull request is known for this agent."
        }
        ActionButton { text: "Try again"; icon.name: "view-refresh"; onClicked: app.pulls.refresh() }
    }

    QQC2.ScrollView {
        id: scroll
        objectName: "pullScroll"
        visible: tab.card.pull === true
        Layout.fillWidth: true
        Layout.fillHeight: true
        contentWidth: availableWidth

        ColumnLayout {
            width: scroll.availableWidth
            spacing: Look.s
            ColumnLayout {
                Layout.fillWidth: true
                Layout.margins: Look.l
                spacing: Look.l

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Look.s
                    RowLayout {
                        Words { Layout.fillWidth: true; text: tab.card.ref || ""; font.family: "monospace"; quiet: true }
                        ToneChip { objectName: "pullChangesChip"; visible: !!tab.card.changesRequested; text: "Changes requested"; tone: "attention" }
                        ToneChip { objectName: "pullChip"; visible: text !== ""; text: tab.card.chipText || ""; tone: tab.card.chipTone || "neutral" }
                    }
                    Words { objectName: "pullTitle"; Layout.fillWidth: true; text: tab.card.title || ""; wrapMode: Text.Wrap; font.pixelSize: Look.size(17); font.weight: Font.DemiBold }
                    Words { Layout.fillWidth: true; text: tab.card.branch || ""; font.family: "monospace"; quiet: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere }
                }
                Warning { visible: !!tab.card.problem; text: app.plainText(tab.card.problem || "") }
                Repeater {
                    model: tab.card.notes || []
                    Warning { required property string modelData; text: app.plainText(modelData) }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Look.xs
                    Section {
                        title: "Checks"
                        count: tab.checks.length
                        ShowMore { objectName: "moreChecks"; hidden: tab.checks.length - tab.checksShown; onClicked: tab.checksShown += 100 }
                    }
                    Words { visible: tab.checks.length === 0; text: "This pull request has no checks."; quiet: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    Repeater {
                        // By count, so that an open log keeps its place while the checks are read again.
                        model: Math.min(tab.checks.length, tab.checksShown)
                        ColumnLayout {
                            id: checkRow
                            required property int index
                            // Filled by hand: a binding on tab.checks was not evaluated here before the row was complete, or at all.
                            property var entry: ({})
                            Component.onCompleted: entry = tab.checks[index] || {}
                            Connections { target: tab; function onChecksChanged() { checkRow.entry = tab.checks[checkRow.index] || {} } }
                            Layout.fillWidth: true
                            spacing: Look.s
                            RowLayout {
                                Layout.fillWidth: true
                                QQC2.CheckBox {
                                    objectName: "pullMark_" + checkRow.entry.id
                                    visible: checkRow.entry.state === "failed"
                                    checked: checkRow.entry.marked === true
                                    Accessible.name: "Select " + checkRow.entry.name
                                    onToggled: app.pulls.mark(checkRow.entry.id, checked)
                                }
                                Kirigami.Icon { source: tab.stateIcon(checkRow.entry.state); implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
                                Words { visible: !checkRow.entry.hasLog; text: checkRow.entry.name || ""; font.weight: checkRow.entry.state === "failed" ? Font.DemiBold : Font.Normal; Layout.fillWidth: true }
                                T.AbstractButton {
                                    id: checkName
                                    objectName: "pullCheck_" + checkRow.entry.id
                                    visible: checkRow.entry.hasLog === true
                                    Layout.fillWidth: true
                                    Layout.minimumWidth: 0
                                    implicitHeight: Look.control
                                    icon.name: checkRow.entry.open ? "arrow-down" : "arrow-right"
                                    text: app.plainText(checkRow.entry.name || "")
                                    hoverEnabled: true
                                    Accessible.role: Accessible.Button
                                    Accessible.name: text
                                    Accessible.description: checkRow.entry.open ? "Hides the log" : "Shows the log"
                                    onClicked: app.pulls.toggleLog(checkRow.entry.id)
                                    contentItem: RowLayout {
                                        spacing: Look.s
                                        Glyph { source: checkName.icon.name; size: 16; Layout.leftMargin: Look.xs }
                                        Words { text: checkRow.entry.name || ""; font.weight: Font.DemiBold; Layout.fillWidth: true }
                                    }
                                    background: Rectangle { radius: Look.radius; color: checkName.hovered ? Look.hover : "transparent"; border.width: checkName.visualFocus ? 2 : 0; border.color: Look.focus }
                                }
                                Open { url: checkRow.entry.url || "" }
                                Words { text: checkRow.entry.words || ""; quiet: true; small: true }
                            }
                            MarkdownView { visible: checkRow.entry.state === "failed" && !!checkRow.entry.text; markdown: checkRow.entry.text || ""; Layout.fillWidth: true; padding: 0 }
                            ColumnLayout {
                                visible: checkRow.entry.open === true && checkRow.entry.hasLog === true
                                Layout.fillWidth: true
                                QQC2.BusyIndicator { visible: checkRow.entry.logState === "loading" }
                                Warning { visible: checkRow.entry.logState === "failed"; text: app.plainText(checkRow.entry.log || "") }
                                Words { visible: checkRow.entry.logState === "loaded" && !!checkRow.entry.step; text: "Step: " + (checkRow.entry.step || ""); quiet: true; small: true; Layout.fillWidth: true }
                                Rectangle {
                                    visible: checkRow.entry.logState === "loaded"
                                    Layout.fillWidth: true
                                    implicitHeight: Math.min(logText.implicitHeight, Look.size(290))
                                    radius: Look.radius
                                    color: Look.toneWash("bad")
                                    QQC2.ScrollView {
                                        anchors.fill: parent
                                        QQC2.TextArea {
                                            id: logText
                                            objectName: "pullLog_" + checkRow.entry.id
                                            readOnly: true
                                            selectByMouse: true
                                            textFormat: TextEdit.PlainText
                                            wrapMode: TextEdit.NoWrap
                                            font.family: "monospace"
                                            font.pointSize: Kirigami.Theme.smallFont.pointSize
                                            background: null
                                            text: checkRow.entry.logState === "loaded" ? checkRow.entry.log : ""
                                            // The end is where it fails.
                                            onTextChanged: cursorPosition = text.lastIndexOf("\n") + 1
                                        }
                                    }
                                }
                                RowLayout {
                                    visible: checkRow.entry.logState === "loaded"
                                    Words { visible: checkRow.entry.truncated === true; text: "Only the part around the error."; quiet: true; small: true }
                                    Item { Layout.fillWidth: true }
                                    ActionButton { objectName: "pullSend_" + checkRow.entry.id; text: "Send to agent"; enabled: !tab.card.busy; onClicked: app.pulls.sendOne(checkRow.entry.id) }
                                }
                            }
                        }
                    }
                }

                ColumnLayout {
                    visible: tab.threads.length > 0
                    Layout.fillWidth: true
                    spacing: Look.s
                    Section {
                        title: "Comments not resolved"
                        count: tab.threads.length
                        ShowMore { objectName: "moreThreads"; hidden: tab.threads.length - tab.threadsShown; onClicked: tab.threadsShown += 100 }
                    }
                    Repeater {
                        model: Math.min(tab.threads.length, tab.threadsShown)
                        ColumnLayout {
                            id: threadRow
                            required property int index
                            // Filled by hand: a binding on tab.threads was not evaluated here before the row was complete, or at all.
                            property var entry: ({})
                            Component.onCompleted: entry = tab.threads[index] || {}
                            Connections { target: tab; function onThreadsChanged() { threadRow.entry = tab.threads[threadRow.index] || {} } }
                            Layout.fillWidth: true
                            spacing: Look.s
                            Words { visible: threadRow.entry.showPath === true; Layout.fillWidth: true; text: threadRow.entry.path || ""; font.family: "monospace"; font.weight: Font.DemiBold; elide: Text.ElideMiddle }
                            Rectangle {
                                Layout.fillWidth: true
                                implicitHeight: body.implicitHeight + Look.m * 2
                                radius: Look.cardRadius
                                color: Look.card
                                border.color: Look.line
                                ColumnLayout {
                                    id: body
                                    x: Look.m
                                    y: Look.m
                                    width: parent.width - Look.m * 2
                                    RowLayout {
                                        QQC2.CheckBox {
                                            objectName: "pullMark_" + threadRow.entry.id
                                            checked: threadRow.entry.marked === true
                                            Accessible.name: "Select the comment on " + threadRow.entry.path
                                            onToggled: app.pulls.mark(threadRow.entry.id, checked)
                                        }
                                        Words { text: threadRow.entry.line || ""; font.weight: Font.DemiBold }
                                        Words { visible: threadRow.entry.outdated === true; text: "the line has changed since"; quiet: true; small: true; Layout.fillWidth: true; Layout.minimumWidth: 0 }
                                        Item { Layout.fillWidth: true }
                                        Open { url: threadRow.entry.url || "" }
                                    }
                                    Repeater {
                                        model: threadRow.entry.comments || []
                                        ColumnLayout {
                                            id: comment
                                            required property var modelData
                                            Layout.fillWidth: true
                                            spacing: 0
                                            Words { text: comment.modelData.who; quiet: true; small: true }
                                            MarkdownView { markdown: comment.modelData.body; Layout.fillWidth: true; padding: 0 }
                                        }
                                    }
                                    ActionButton { objectName: "pullSend_" + threadRow.entry.id; Layout.alignment: Qt.AlignRight; text: "Send to agent"; enabled: !tab.card.busy; onClicked: app.pulls.sendOne(threadRow.entry.id) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Rectangle { visible: tab.card.pull === true; Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
    ColumnLayout {
        visible: tab.card.pull === true
        Layout.fillWidth: true
        Layout.margins: Look.l
        Layout.bottomMargin: Look.s
        spacing: Look.s
        Warning { objectName: "pullNote"; visible: !!tab.card.note; text: app.plainText(tab.card.note || "") }
        Flow {
            Layout.fillWidth: true
            spacing: Look.s
            ActionButton { text: "Open in GitHub"; icon.name: "internet-services"; onClicked: app.openWebLink(tab.card.url) }
            PrimaryButton { objectName: "pullSendAll"; implicitHeight: Look.control; visible: tab.card.canSend === true; enabled: !tab.card.busy; text: tab.card.sendLabel || ""; onClicked: app.pulls.sendMarked() }
            ActionButton { objectName: "pullReady"; visible: tab.card.state === "draft"; enabled: !tab.card.busy; text: "Ready for review"; onClicked: app.pulls.ready(tab.watched, tab.card.url) }
            Dropdown {
                id: method
                objectName: "pullMethod"
                visible: tab.card.state === "open" && (tab.card.methods || []).length > 1
                textRole: "label"
                valueRole: "id"
                model: tab.card.methods || []
                currentIndex: (tab.card.methods || []).findIndex(m => m.id === tab.card.method)
                Accessible.name: "How to merge"
                onActivated: app.pulls.setMethod(currentValue)
            }
            ActionButton {
                objectName: "pullMerge"
                visible: tab.card.state === "open"
                enabled: tab.card.canMerge === true && !tab.card.busy
                text: "Merge\u2026"
                icon.name: "vcs-merge"
                onClicked: confirm.ask()
            }
            PrimaryButton { objectName: "pullFinish"; implicitHeight: Look.control; visible: tab.card.canFinish === true; text: "Finish agent"; onClicked: tab.finishRequested() }
            QQC2.BusyIndicator { visible: tab.card.busy === true; implicitHeight: Look.control; implicitWidth: implicitHeight }
        }
    }

    // A pull request that was pasted wrong, or found wrong, can be changed or forgotten.
    RowLayout {
        visible: tab.card.known === true
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.m
        spacing: Look.s
        ActionButton { objectName: "pullFollowOther"; kind: "ghost"; text: "Follow another\u2026"; enabled: !tab.card.busy; onClicked: { url.text = ""; follow.agentId = tab.watched; follow.open() } }
        ActionButton { objectName: "pullStop"; kind: "ghost"; text: "Stop following"; enabled: !tab.card.busy; onClicked: app.pulls.setUrl(tab.watched, "") }
    }
    SyDialog {
        id: follow
        objectName: "followDialog"
        title: "Follow another pull request"
        property string agentId: ""
        ColumnLayout {
            EntryField { id: url; objectName: "pullUrlField"; Accessible.name: "Pull request address"; Layout.fillWidth: true; placeholderText: "https://github.com/owner/repository/pull/1" }
        }
        footer: DialogButtons {
            objectName: "followButtons"
            acceptText: "Follow"
            onRejected: follow.close()
            onAccepted: {
                if (url.text.trim() === "") return
                follow.close()
                app.pulls.setUrl(follow.agentId, url.text)
            }
        }
    }

    SyDialog {
        id: confirm
        objectName: "mergeDialog"
        /// What the owner was shown: a commit pushed afterwards is not merged by this.
        property var shown: ({})
        function ask() {
            const methods = tab.card.methods || []
            const chosen = methods.find(m => m.id === tab.card.method)
            shown = { agentId: tab.watched, method: tab.card.method, label: chosen ? chosen.label : "", head: tab.card.head, from: tab.card.from, base: tab.card.base,
                      repo: tab.card.repo, number: tab.card.number, title: tab.card.title }
            open()
        }
        title: "Merge this pull request?"
        ColumnLayout {
            Words {
                objectName: "mergeQuestion"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Merge " + confirm.shown.from + " into " + confirm.shown.base + "?\n\n" + confirm.shown.repo + " #" + confirm.shown.number + ": " + confirm.shown.title
                      + ". " + confirm.shown.label + ", at commit " + String(confirm.shown.head).slice(0, 8) + "."
            }
        }
        footer: DialogButtons {
            objectName: "mergeButtons"
            acceptText: "Merge"
            enterSubmits: false // a merge cannot be taken back: a click or Space
            onRejected: confirm.close()
            onAccepted: { confirm.close(); app.pulls.merge(confirm.shown.agentId, confirm.shown.method, confirm.shown.head) }
        }
    }
}
