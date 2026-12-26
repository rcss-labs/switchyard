import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The chosen inbox item laid out as at its source, with what can be done with it. What it shows is `app.reader`.
ColumnLayout {
    id: detail
    readonly property var item: app.reader.item
    readonly property bool has: item.id !== undefined
    signal send(var item)
    signal failed(string message)
    spacing: 0
    readonly property string sourceName: item.source === "jira" ? "Jira" : item.source === "github" ? "GitHub" : item.source === "yumdrake" ? "Yumdrake" : item.source === "aws" ? "AWS" : "Slack"
    readonly property string linkLabel: { app.settings.yumdrake_url; return has ? app.linkLabel(item.source, item.url) : "" }
    readonly property int step: Look.xs
    property string shownId: ""
    /// What can be done with the item. Set only when it differs, so that an open menu stays.
    property var actions: []
    function takeActions() {
        const next = app.reader.item.actions || []
        if (JSON.stringify(next) !== JSON.stringify(actions)) actions = next
    }
    Component.onCompleted: takeActions()
    readonly property string actionBusy: has && app.itemActions.revision >= 0 ? app.itemActions.busy(item.id) : ""
    readonly property string actionError: has && app.itemActions.revision >= 0 ? app.itemActions.error(item.id) : ""

    /// The owner acted on the item: an item that was only shown is read now.
    function choose() { if (app.reader.unopened) app.reader.open(item.id) }

    Connections {
        target: app.reader
        // Another item starts at its top; the same one, read again, stays where it is.
        function onItemChanged() {
            detail.takeActions()
            const id = app.reader.item.id || ""
            if (id === detail.shownId) return
            detail.shownId = id
            scroll.contentY = 0
        }
        function onFailed(message) { detail.failed(message) }
    }

    Item {
        Layout.fillWidth: true
        Layout.fillHeight: true
        visible: !detail.has
        EmptyNote {
            anchors.centerIn: parent
            width: parent.width - Look.xl * 2
            iconName: "mail-folder-inbox"
            title: "Nothing chosen"
            text: "Choose an item to read it here."
        }
    }

    Flickable {
        id: scroll
        objectName: "inboxScroll"
        visible: detail.has
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        contentWidth: width
        contentHeight: page.implicitHeight + Look.xl * 2
        boundsBehavior: Flickable.StopAtBounds
        QQC2.ScrollBar.vertical: ThinBar {}

        Column {
            id: page
            x: Look.xl
            y: Look.xl
            // A reading column: longer lines are hard to follow.
            width: Math.max(0, Math.min(scroll.width - Look.xl * 2, Look.size(680)))

            TextEdit {
                objectName: "inboxTitle"
                width: parent.width
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText // from outside: never markup
                wrapMode: TextEdit.Wrap
                text: detail.item.title || ""
                color: Look.ink
                selectionColor: Brand.signalOrange
                selectedTextColor: Brand.carbon
                font.pixelSize: Look.size(20)
                font.weight: Font.DemiBold
            }
            Words {
                width: parent.width
                visible: text !== ""
                topPadding: Look.xs
                wrapMode: Text.Wrap
                text: detail.item.subtitle || ""
                quiet: true
            }
            // Source and type, and number: in a narrow window the number goes below, never cut.
            Flow {
                id: origin
                width: parent.width
                topPadding: Look.s
                spacing: Look.s
                Glyph {
                    source: detail.item.source === "slack" ? "dialog-messages" : detail.item.source === "github" ? "vcs-merge-request" : detail.item.source === "yumdrake" ? "run-build" : detail.item.source === "aws" ? "cloudstatus" : "view-task"
                    size: 16
                }
                Words {
                    objectName: "inboxKind"
                    text: detail.sourceName + (detail.item.typeLabel ? " \u00b7 " + detail.item.typeLabel : "")
                    quiet: true
                }
                Words {
                    width: Math.min(Math.ceil(implicitWidth), origin.width)
                    visible: text !== ""
                    // A Slack message has no number worth reading.
                    text: detail.item.source === "slack" ? "" : detail.item.readableId || ""
                    elide: Text.ElideMiddle
                    quiet: true
                    font.family: "monospace"
                }
            }
            Flow {
                width: parent.width
                topPadding: Look.m
                visible: chips.count > 0
                spacing: Look.s
                Repeater {
                    id: chips
                    model: detail.item.chips || []
                    ToneChip {
                        required property var modelData
                        objectName: "inboxChip"
                        width: Math.min(implicitWidth, page.width)
                        text: modelData.text || ""
                        tone: modelData.tone || "neutral"
                    }
                }
            }
            // One primary action: to give the item to an agent, or to go to the one that has it.
            Flow {
                width: parent.width
                topPadding: Look.l
                spacing: Look.s
                ActionButton {
                    objectName: "inboxSend"
                    kind: "primary"
                    visible: !detail.item.sessionId
                    text: "Send to agent"
                    icon.name: "document-send"
                    onClicked: { const item = detail.item; detail.choose(); detail.send(item) }
                }
                ActionButton { kind: "primary"; visible: !!detail.item.sessionId; text: "Open agent"; icon.name: "go-next"; onClicked: app.openAgent(detail.item.sessionId, "terminal") }
                ActionButton {
                    objectName: "inboxDetailLink"
                    visible: detail.linkLabel !== ""
                    text: app.plainText(detail.linkLabel)
                    icon.name: "internet-services"
                    onClicked: { detail.choose(); app.openWebLink(detail.item.url) }
                }
                Repeater {
                    model: detail.actions.filter(a => a.input !== "text" && a.input !== "optional_text")
                    ItemActionButton {
                        required property var modelData
                        doing: modelData
                        item: detail.item
                    }
                }
                ActionButton {
                    objectName: "inboxDismiss"
                    kind: "ghost"
                    visible: !detail.item.dismissed
                    text: "Dismiss"
                    icon.name: "dialog-close"
                    onClicked: { app.putAway([detail.item.id]); app.call("inbox.dismiss", { id: detail.item.id }, function(ok, r, m) { if (!ok) detail.failed(m) }) }
                }
                ActionButton {
                    kind: "ghost"
                    visible: detail.has && !detail.item.seen
                    text: "Mark seen"
                    icon.name: "mail-mark-read"
                    onClicked: app.call("inbox.mark_seen", { id: detail.item.id }, function(ok, r, m) { if (!ok) detail.failed(m) })
                }
                Words { visible: !!detail.item.sessionId; height: Look.control; verticalAlignment: Text.AlignVCenter; text: "An agent is already working on this"; quiet: true }
            }
            Row {
                objectName: "itemSaving"
                visible: detail.actionBusy !== ""
                topPadding: Look.s
                spacing: Look.s
                QQC2.BusyIndicator { running: parent.visible; width: Look.size(22); height: width }
                Words { text: "Saving\u2026"; quiet: true }
            }
            Item { visible: problemMessage.visible; width: 1; height: Look.s }
            Kirigami.InlineMessage {
                id: problemMessage
                objectName: "itemActionError"
                width: parent.width
                visible: detail.actionError !== ""
                type: Kirigami.MessageType.Error
                text: app.plainText(detail.actionError)
                actions: Kirigami.Action { text: "Close"; onTriggered: app.itemActions.dismissError(detail.item.id) }
            }
            Item { visible: changes.visible; width: 1; height: Look.l }
            Rectangle {
                id: changes
                objectName: "inboxChanges"
                visible: !!detail.item.changes && detail.item.changes.length > 0
                width: parent.width
                height: changed.implicitHeight + Look.m * 2
                radius: Look.radius
                color: Look.toneWash("attention")
                Column {
                    id: changed
                    x: Look.l
                    y: Look.m
                    width: parent.width - Look.l * 2
                    spacing: Look.xs
                    Words { text: "Changed since you last looked"; font.weight: Font.DemiBold; color: Look.toneInk("attention") }
                    Repeater {
                        model: detail.item.changes || []
                        Words {
                            required property string modelData
                            width: changed.width
                            wrapMode: Text.Wrap
                            text: "\u2022 " + modelData
                        }
                    }
                }
            }
            Item { visible: ready.visible; width: 1; height: Look.l }
            ReadyCard {
                id: ready
                width: parent.width
                item: detail.item
                onStartAnyway: { const item = detail.item; detail.choose(); detail.send(item) }
            }
            Item { visible: panel.visible; width: 1; height: Look.l }
            Rectangle {
                id: panel
                visible: facts.count > 0
                width: parent.width
                height: cells.implicitHeight + Look.m * 2
                radius: Look.cardRadius
                color: "transparent"
                border.color: Look.line
                Flow {
                    id: cells
                    x: Look.l
                    y: Look.m
                    width: parent.width - Look.l * 2
                    spacing: Look.m
                    Repeater {
                        id: facts
                        model: detail.item.facts || []
                        Column {
                            id: fact
                            required property var modelData
                            objectName: "inboxFact"
                            spacing: 2
                            rightPadding: Look.l
                            Words { text: fact.modelData.label || ""; quiet: true; small: true }
                            Words {
                                width: Math.min(implicitWidth, cells.width - Look.l)
                                wrapMode: Text.Wrap
                                text: fact.modelData.text || ""
                            }
                        }
                    }
                }
            }
            Item { visible: comment.visible; width: 1; height: Look.l }
            ItemComment {
                id: comment
                width: parent.width
                item: detail.item
                actions: detail.actions.filter(a => a.input === "text" || a.input === "optional_text")
            }
            // Why the source did not answer, quietly: what was stored is below.
            Flow {
                objectName: "inboxDetailError"
                width: parent.width
                topPadding: Look.m
                visible: app.reader.detailError !== ""
                spacing: Look.s
                Words {
                    width: Math.min(implicitWidth, page.width)
                    height: Math.max(implicitHeight, retry.height)
                    verticalAlignment: Text.AlignVCenter
                    wrapMode: Text.Wrap
                    text: app.reader.detailError
                    quiet: true
                }
                ActionButton { id: retry; objectName: "inboxDetailRetry"; text: "Try again"; icon.name: "view-refresh"; kind: "ghost"; onClicked: app.reader.open(detail.item.id) }
            }
            Item { visible: reading.visible; width: 1; height: Look.m }
            RowLayout {
                id: reading
                visible: app.reader.loading || app.reader.unopened
                spacing: Look.s
                QQC2.BusyIndicator { visible: app.reader.loading; running: visible; Layout.preferredWidth: Look.size(22); Layout.preferredHeight: Look.size(22) }
                Words { visible: app.reader.loading; text: "Reading the rest\u2026"; quiet: true }
                ActionButton {
                    objectName: "inboxReadAll"
                    visible: app.reader.unopened
                    text: "Show all"
                    icon.name: "view-more-symbolic"
                    onClicked: app.reader.open(detail.item.id)
                }
            }
            // A Slack conversation: being summarized, or why it was not.
            Item { visible: summarizing.visible; width: 1; height: Look.l }
            RowLayout {
                id: summarizing
                objectName: "inboxSummarizing"
                visible: detail.item.digestState === "working"
                spacing: Look.s
                QQC2.BusyIndicator { running: summarizing.visible; Layout.preferredWidth: Look.size(22); Layout.preferredHeight: Look.size(22) }
                Words { text: "Summarizing\u2026"; quiet: true }
            }
            Item { visible: failed.visible; width: 1; height: Look.l }
            Rectangle {
                id: failed
                visible: detail.item.digestState === "failed"
                width: parent.width
                height: problem.implicitHeight + Look.m * 2
                radius: Look.radius
                color: Look.toneWash("bad")
                RowLayout {
                    id: problem
                    x: Look.l
                    y: Look.m
                    width: parent.width - Look.l - Look.m
                    spacing: Look.m
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2
                        Words { text: "No summary"; font.weight: Font.DemiBold; color: Look.toneInk("bad") }
                        Words {
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            text: detail.item.digestProblem || ""
                            quiet: true
                        }
                    }
                    ActionButton { objectName: "inboxDigestRetry"; text: "Try again"; icon.name: "view-refresh"; onClicked: app.reader.retrySummary() }
                }
            }
            Item { width: 1; height: detail.step * 2 }
            Repeater {
                model: app.reader.blocks
                InboxBlock { width: page.width }
            }
            // A very long item comes in parts; this says that there is more.
            Item { visible: more.visible; width: 1; height: detail.step * 3 }
            ActionButton {
                id: more
                objectName: "inboxShowMore"
                visible: app.reader.blocks.hidden > 0
                text: "Show more (" + app.reader.blocks.hidden + " parts left)"
                icon.name: "view-more-symbolic"
                onClicked: app.reader.blocks.showMore()
            }
        }
    }
}
