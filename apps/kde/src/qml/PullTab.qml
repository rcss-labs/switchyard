import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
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
        QQC2.Label { text: parent.title; font.bold: true; Accessible.role: Accessible.Heading }
        QQC2.Label { visible: parent.count > 0; text: parent.count; opacity: 0.6 }
        Item { Layout.fillWidth: true }
    }
    component ShowMore: QQC2.Button {
        property int hidden
        visible: hidden > 0
        flat: true
        text: "Show more (" + hidden + " hidden)"
    }
    component Open: QQC2.ToolButton {
        property string url
        visible: url !== ""
        icon.name: "internet-services"
        text: "Open in the browser"
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.text: text
        QQC2.ToolTip.visible: hovered
        onClicked: app.openWebLink(url)
    }

    QQC2.BusyIndicator { visible: tab.card.known !== true && !tab.card.note; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: Kirigami.Units.gridUnit }
    ColumnLayout {
        visible: tab.card.pull !== true && (tab.card.known === true || !!tab.card.note)
        Layout.margins: Kirigami.Units.largeSpacing
        QQC2.Label {
            Layout.fillWidth: true
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: tab.card.problem || tab.card.note || "No pull request is known for this agent."
        }
        QQC2.Button { text: "Try again"; icon.name: "view-refresh"; onClicked: app.pulls.refresh() }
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
            spacing: Kirigami.Units.smallSpacing
            ColumnLayout {
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.largeSpacing

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    RowLayout {
                        QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: tab.card.ref || ""; font.family: "monospace"; opacity: 0.7; elide: Text.ElideRight }
                        ToneChip { objectName: "pullChangesChip"; visible: !!tab.card.changesRequested; text: "Changes requested"; tone: "attention" }
                        ToneChip { objectName: "pullChip"; visible: text !== ""; text: tab.card.chipText || ""; tone: tab.card.chipTone || "neutral" }
                    }
                    Kirigami.Heading { objectName: "pullTitle"; level: 3; Layout.fillWidth: true; textFormat: Text.PlainText; text: tab.card.title || ""; wrapMode: Text.Wrap }
                    QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: tab.card.branch || ""; font.family: "monospace"; opacity: 0.7; wrapMode: Text.WrapAtWordBoundaryOrAnywhere }
                }
                Warning { visible: !!tab.card.problem; text: app.plainText(tab.card.problem || "") }
                Repeater {
                    model: tab.card.notes || []
                    Warning { required property string modelData; text: app.plainText(modelData) }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 2
                    Section {
                        title: "Checks"
                        count: tab.checks.length
                        ShowMore { objectName: "moreChecks"; hidden: tab.checks.length - tab.checksShown; onClicked: tab.checksShown += 100 }
                    }
                    QQC2.Label { visible: tab.checks.length === 0; text: "This pull request has no checks."; opacity: 0.7 }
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
                            spacing: Kirigami.Units.smallSpacing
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
                                QQC2.Label { visible: !checkRow.entry.hasLog; textFormat: Text.PlainText; text: checkRow.entry.name || ""; font.bold: checkRow.entry.state === "failed"; Layout.fillWidth: true; elide: Text.ElideRight }
                                QQC2.ToolButton {
                                    objectName: "pullCheck_" + checkRow.entry.id
                                    visible: checkRow.entry.hasLog === true
                                    Layout.fillWidth: true
                                    icon.name: checkRow.entry.open ? "arrow-down" : "arrow-right"
                                    text: app.plainText(checkRow.entry.name || "")
                                    font.bold: true
                                    Accessible.description: checkRow.entry.open ? "Hides the log" : "Shows the log"
                                    onClicked: app.pulls.toggleLog(checkRow.entry.id)
                                }
                                Open { url: checkRow.entry.url || "" }
                                QQC2.Label { text: checkRow.entry.words || ""; opacity: 0.6; font: Kirigami.Theme.smallFont }
                            }
                            MarkdownView { visible: checkRow.entry.state === "failed" && !!checkRow.entry.text; markdown: checkRow.entry.text || ""; Layout.fillWidth: true; padding: 0 }
                            ColumnLayout {
                                visible: checkRow.entry.open === true && checkRow.entry.hasLog === true
                                Layout.fillWidth: true
                                QQC2.BusyIndicator { visible: checkRow.entry.logState === "loading" }
                                Warning { visible: checkRow.entry.logState === "failed"; text: app.plainText(checkRow.entry.log || "") }
                                QQC2.Label { visible: checkRow.entry.logState === "loaded" && !!checkRow.entry.step; textFormat: Text.PlainText; text: "Step: " + (checkRow.entry.step || ""); opacity: 0.6; font: Kirigami.Theme.smallFont }
                                Rectangle {
                                    visible: checkRow.entry.logState === "loaded"
                                    Layout.fillWidth: true
                                    implicitHeight: Math.min(logText.implicitHeight, Kirigami.Units.gridUnit * 16)
                                    radius: Kirigami.Units.cornerRadius
                                    color: Qt.alpha(Kirigami.Theme.negativeTextColor, 0.08)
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
                                    QQC2.Label { visible: checkRow.entry.truncated === true; text: "Only the part around the error."; opacity: 0.6; font: Kirigami.Theme.smallFont }
                                    Item { Layout.fillWidth: true }
                                    QQC2.Button { objectName: "pullSend_" + checkRow.entry.id; text: "Send to agent"; enabled: !tab.card.busy; onClicked: app.pulls.sendOne(checkRow.entry.id) }
                                }
                            }
                        }
                    }
                }

                ColumnLayout {
                    visible: tab.threads.length > 0
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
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
                            spacing: Kirigami.Units.smallSpacing
                            QQC2.Label { visible: threadRow.entry.showPath === true; Layout.fillWidth: true; textFormat: Text.PlainText; text: threadRow.entry.path || ""; font.family: "monospace"; font.bold: true; elide: Text.ElideMiddle }
                            Rectangle {
                                Layout.fillWidth: true
                                implicitHeight: body.implicitHeight + Kirigami.Units.largeSpacing * 2
                                radius: Kirigami.Units.cornerRadius
                                color: Qt.alpha(Kirigami.Theme.textColor, 0.05)
                                ColumnLayout {
                                    id: body
                                    x: Kirigami.Units.largeSpacing
                                    y: Kirigami.Units.largeSpacing
                                    width: parent.width - Kirigami.Units.largeSpacing * 2
                                    RowLayout {
                                        QQC2.CheckBox {
                                            objectName: "pullMark_" + threadRow.entry.id
                                            checked: threadRow.entry.marked === true
                                            Accessible.name: "Select the comment on " + threadRow.entry.path
                                            onToggled: app.pulls.mark(threadRow.entry.id, checked)
                                        }
                                        QQC2.Label { text: threadRow.entry.line || ""; font.bold: true }
                                        QQC2.Label { visible: threadRow.entry.outdated === true; text: "the line has changed since"; opacity: 0.6; font: Kirigami.Theme.smallFont }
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
                                            QQC2.Label { textFormat: Text.PlainText; text: comment.modelData.who; opacity: 0.6; font: Kirigami.Theme.smallFont }
                                            MarkdownView { markdown: comment.modelData.body; Layout.fillWidth: true; padding: 0 }
                                        }
                                    }
                                    QQC2.Button { objectName: "pullSend_" + threadRow.entry.id; Layout.alignment: Qt.AlignRight; text: "Send to agent"; enabled: !tab.card.busy; onClicked: app.pulls.sendOne(threadRow.entry.id) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Kirigami.Separator { visible: tab.card.pull === true; Layout.fillWidth: true }
    ColumnLayout {
        visible: tab.card.pull === true
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        Warning { objectName: "pullNote"; visible: !!tab.card.note; text: app.plainText(tab.card.note || "") }
        Flow {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            QQC2.Button { text: "Open in GitHub"; icon.name: "internet-services"; onClicked: app.openWebLink(tab.card.url) }
            PrimaryButton { objectName: "pullSendAll"; visible: tab.card.canSend === true; enabled: !tab.card.busy; text: tab.card.sendLabel || ""; onClicked: app.pulls.sendMarked() }
            QQC2.Button { objectName: "pullReady"; visible: tab.card.state === "draft"; enabled: !tab.card.busy; text: "Ready for review"; onClicked: app.pulls.ready(tab.watched, tab.card.url) }
            QQC2.ComboBox {
                id: method
                objectName: "pullMethod"
                visible: tab.card.state === "open" && (tab.card.methods || []).length > 1
                textRole: "label"
                valueRole: "id"
                model: tab.card.methods || []
                currentIndex: (tab.card.methods || []).findIndex(m => m.id === tab.card.method)
                onActivated: app.pulls.setMethod(currentValue)
            }
            QQC2.Button {
                objectName: "pullMerge"
                visible: tab.card.state === "open"
                enabled: tab.card.canMerge === true && !tab.card.busy
                text: "Merge\u2026"
                icon.name: "vcs-merge"
                onClicked: confirm.ask()
            }
            PrimaryButton { objectName: "pullFinish"; visible: tab.card.canFinish === true; text: "Finish agent"; onClicked: tab.finishRequested() }
            QQC2.BusyIndicator { visible: tab.card.busy === true; implicitHeight: Kirigami.Units.gridUnit * 1.5; implicitWidth: implicitHeight }
        }
    }

    // A pull request that was pasted wrong, or found wrong, can be changed or forgotten.
    RowLayout {
        visible: tab.card.known === true
        Layout.margins: Kirigami.Units.smallSpacing
        QQC2.Button { objectName: "pullFollowOther"; flat: true; text: "Follow another\u2026"; enabled: !tab.card.busy; onClicked: { url.text = ""; follow.agentId = tab.watched; follow.open() } }
        QQC2.Button { objectName: "pullStop"; flat: true; text: "Stop following"; enabled: !tab.card.busy; onClicked: app.pulls.setUrl(tab.watched, "") }
    }
    SyDialog {
        id: follow
        objectName: "followDialog"
        title: "Follow another pull request"
        property string agentId: ""
        ColumnLayout {
            QQC2.TextField { id: url; objectName: "pullUrlField"; Layout.fillWidth: true; placeholderText: "https://github.com/owner/repository/pull/1" }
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
            QQC2.Label {
                objectName: "mergeQuestion"
                Layout.fillWidth: true
                textFormat: Text.PlainText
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
