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
    readonly property string sourceName: item.source === "jira" ? "Jira" : item.source === "github" ? "GitHub" : "Slack"
    readonly property string linkLabel: has ? app.linkLabel(item.source, item.url) : ""
    readonly property color quiet: Qt.alpha(Kirigami.Theme.textColor, 0.68)
    readonly property int step: Kirigami.Units.smallSpacing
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

    Kirigami.PlaceholderMessage {
        Layout.fillWidth: true
        Layout.fillHeight: true
        visible: !detail.has
        icon.name: "mail-folder-inbox"
        text: "Nothing chosen"
        explanation: "Choose an item to read it here."
    }

    QQC2.ScrollView {
        id: view
        visible: detail.has
        Layout.fillWidth: true
        Layout.fillHeight: true
        QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

        Flickable {
            id: scroll
            objectName: "inboxScroll"
            clip: true
            contentWidth: width
            contentHeight: page.implicitHeight + Kirigami.Units.gridUnit * 2
            boundsBehavior: Flickable.StopAtBounds

            Column {
                id: page
                x: Kirigami.Units.gridUnit
                y: Kirigami.Units.gridUnit
                // Lines longer than about 760 points are hard to follow.
                width: Math.max(0, Math.min(scroll.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 42))

                // Source and type, number, and the way to the source.
                RowLayout {
                    width: parent.width
                    spacing: detail.step * 2
                    Flow { // in a narrow window the number goes below, never cut
                        id: origin
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: detail.step * 2
                        Kirigami.Icon {
                            source: detail.item.source === "slack" ? "dialog-messages" : detail.item.source === "github" ? "vcs-merge-request" : "view-task"
                            width: Kirigami.Units.iconSizes.small
                            height: width
                        }
                        QQC2.Label {
                            objectName: "inboxKind"
                            textFormat: Text.PlainText
                            text: detail.sourceName + (detail.item.typeLabel ? " \u00b7 " + detail.item.typeLabel : "")
                            color: detail.quiet
                        }
                        QQC2.Label {
                            width: Math.min(Math.ceil(implicitWidth), origin.width)
                            visible: text !== ""
                            textFormat: Text.PlainText
                            // A Slack message has no number worth reading.
                            text: detail.item.source === "slack" ? "" : detail.item.externalId || ""
                            elide: Text.ElideMiddle
                            color: detail.quiet
                            font.family: "monospace"
                        }
                    }
                    QQC2.Button {
                        objectName: "inboxDetailLink"
                        visible: detail.linkLabel !== ""
                        text: app.plainText(detail.linkLabel)
                        icon.name: "internet-services"
                        flat: true
                        onClicked: { detail.choose(); app.openWebLink(detail.item.url) }
                    }
                }
                Item { width: 1; height: detail.step * 2 }
                TextEdit {
                    objectName: "inboxTitle"
                    width: parent.width
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText // from outside: never markup
                    wrapMode: TextEdit.Wrap
                    text: detail.item.title || ""
                    color: Kirigami.Theme.textColor
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    font.family: Kirigami.Theme.defaultFont.family
                    font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.7
                    font.weight: Font.Bold
                }
                QQC2.Label {
                    width: parent.width
                    visible: text !== ""
                    topPadding: detail.step
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: detail.item.subtitle || ""
                    color: detail.quiet
                }
                Flow {
                    width: parent.width
                    topPadding: detail.step * 3
                    visible: chips.count > 0
                    spacing: detail.step * 1.5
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
                Item { visible: panel.visible; width: 1; height: detail.step * 3 }
                Rectangle {
                    id: panel
                    visible: facts.count > 0
                    width: parent.width
                    height: cells.implicitHeight + detail.step * 4
                    radius: Kirigami.Units.cornerRadius
                    color: Qt.alpha(Kirigami.Theme.textColor, 0.045)
                    Flow {
                        id: cells
                        x: detail.step * 3
                        y: detail.step * 2
                        width: parent.width - detail.step * 6
                        spacing: detail.step * 3
                        Repeater {
                            id: facts
                            model: detail.item.facts || []
                            Column {
                                id: fact
                                required property var modelData
                                objectName: "inboxFact"
                                spacing: 1
                                rightPadding: Kirigami.Units.gridUnit
                                QQC2.Label { textFormat: Text.PlainText; text: fact.modelData.label || ""; color: detail.quiet; font: Kirigami.Theme.smallFont }
                                QQC2.Label {
                                    width: Math.min(implicitWidth, cells.width - Kirigami.Units.gridUnit)
                                    wrapMode: Text.Wrap
                                    textFormat: Text.PlainText
                                    text: fact.modelData.text || ""
                                }
                            }
                        }
                    }
                }
                Item { visible: ready.visible; width: 1; height: detail.step * 3 }
                ReadyCard {
                    id: ready
                    width: parent.width
                    item: detail.item
                    onStartAnyway: { const item = detail.item; detail.choose(); detail.send(item) }
                }
                Flow {
                    width: parent.width
                    topPadding: detail.step * 4
                    spacing: detail.step * 2
                    // Beside the orange button the others are as tall as it is.
                    PrimaryButton {
                        id: send
                        objectName: "inboxSend"
                        visible: !detail.item.sessionId
                        text: "Send to agent"
                        icon.name: "media-playback-start"
                        onClicked: { const item = detail.item; detail.choose(); detail.send(item) }
                    }
                    QQC2.Button { visible: !!detail.item.sessionId; height: send.implicitHeight; text: "Open agent"; icon.name: "go-next"; onClicked: app.openAgent(detail.item.sessionId, "terminal") }
                    Repeater {
                        model: detail.actions.filter(a => a.input !== "text" && a.input !== "optional_text")
                        ItemActionButton {
                            required property var modelData
                            doing: modelData
                            item: detail.item
                            height: send.implicitHeight
                        }
                    }
                    QQC2.Button {
                        objectName: "inboxDismiss"
                        visible: !detail.item.dismissed
                        height: send.implicitHeight
                        text: "Dismiss"
                        icon.name: "dialog-close"
                        onClicked: { app.putAway([detail.item.id]); app.call("inbox.dismiss", { id: detail.item.id }, function(ok, r, m) { if (!ok) detail.failed(m) }) }
                    }
                    QQC2.Button {
                        visible: detail.has && !detail.item.seen
                        height: send.implicitHeight
                        text: "Mark seen"
                        icon.name: "mail-mark-read"
                        onClicked: app.call("inbox.mark_seen", { id: detail.item.id }, function(ok, r, m) { if (!ok) detail.failed(m) })
                    }
                    QQC2.Label { visible: !!detail.item.sessionId; height: send.implicitHeight; verticalAlignment: Text.AlignVCenter; text: "An agent is already working on this"; color: detail.quiet }
                }
                Row {
                    objectName: "itemSaving"
                    visible: detail.actionBusy !== ""
                    topPadding: detail.step * 2
                    spacing: detail.step * 2
                    QQC2.BusyIndicator { running: parent.visible; width: Kirigami.Units.iconSizes.smallMedium; height: width }
                    QQC2.Label { text: "Saving\u2026"; color: detail.quiet }
                }
                Item { visible: problemMessage.visible; width: 1; height: detail.step * 2 }
                Kirigami.InlineMessage {
                    id: problemMessage
                    objectName: "itemActionError"
                    width: parent.width
                    visible: detail.actionError !== ""
                    type: Kirigami.MessageType.Error
                    text: app.plainText(detail.actionError)
                    actions: Kirigami.Action { text: "Close"; onTriggered: app.itemActions.dismissError(detail.item.id) }
                }
                Item { visible: comment.visible; width: 1; height: detail.step * 3 }
                ItemComment {
                    id: comment
                    width: parent.width
                    item: detail.item
                    actions: detail.actions.filter(a => a.input === "text" || a.input === "optional_text")
                }
                Item { visible: changes.visible; width: 1; height: detail.step * 3 }
                Rectangle {
                    id: changes
                    objectName: "inboxChanges"
                    visible: !!detail.item.changes && detail.item.changes.length > 0
                    width: parent.width
                    height: changed.implicitHeight + detail.step * 4
                    radius: Kirigami.Units.cornerRadius
                    color: Qt.alpha(Brand.signalOrange, 0.11)
                    Column {
                        id: changed
                        x: detail.step * 3
                        y: detail.step * 2
                        width: parent.width - detail.step * 6
                        QQC2.Label { text: "Changed since you last looked"; font.bold: true; color: Brand.tone(Kirigami.Theme.backgroundColor.hslLightness < 0.5, "attention", Kirigami.Theme.textColor) }
                        Repeater {
                            model: detail.item.changes || []
                            QQC2.Label {
                                required property string modelData
                                width: changed.width
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                text: "\u2022 " + modelData
                            }
                        }
                    }
                }
                // Why the source did not answer, quietly: what was stored is below.
                Flow {
                    objectName: "inboxDetailError"
                    width: parent.width
                    topPadding: detail.step * 3
                    visible: app.reader.detailError !== ""
                    spacing: detail.step * 2
                    QQC2.Label {
                        width: Math.min(implicitWidth, page.width)
                        height: Math.max(implicitHeight, retry.height)
                        verticalAlignment: Text.AlignVCenter
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                        text: app.reader.detailError
                        color: detail.quiet
                    }
                    QQC2.Button { id: retry; objectName: "inboxDetailRetry"; text: "Try again"; icon.name: "view-refresh"; flat: true; onClicked: app.reader.open(detail.item.id) }
                }
                Item { visible: reading.visible; width: 1; height: detail.step * 3 }
                RowLayout {
                    id: reading
                    visible: app.reader.loading || app.reader.unopened
                    spacing: detail.step * 2
                    QQC2.BusyIndicator { visible: app.reader.loading; running: visible; Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium; Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium }
                    QQC2.Label { visible: app.reader.loading; text: "Reading the rest\u2026"; color: detail.quiet }
                    QQC2.Button {
                        objectName: "inboxReadAll"
                        visible: app.reader.unopened
                        text: "Show all"
                        icon.name: "view-more-symbolic"
                        onClicked: app.reader.open(detail.item.id)
                    }
                }
                // A Slack conversation: being summarized, or why it was not.
                Item { visible: summarizing.visible; width: 1; height: detail.step * 4 }
                RowLayout {
                    id: summarizing
                    objectName: "inboxSummarizing"
                    visible: detail.item.digestState === "working"
                    spacing: detail.step * 2
                    QQC2.BusyIndicator { running: summarizing.visible; Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium; Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium }
                    QQC2.Label { text: "Summarizing\u2026"; color: detail.quiet }
                }
                Item { visible: failed.visible; width: 1; height: detail.step * 4 }
                Rectangle {
                    id: failed
                    visible: detail.item.digestState === "failed"
                    width: parent.width
                    height: problem.implicitHeight + detail.step * 4
                    radius: Kirigami.Units.cornerRadius
                    readonly property color ink: Brand.tone(Kirigami.Theme.backgroundColor.hslLightness < 0.5, "bad", Kirigami.Theme.textColor)
                    color: Qt.alpha(ink, 0.08)
                    border.width: 1
                    border.color: Qt.alpha(ink, 0.35)
                    RowLayout {
                        id: problem
                        x: detail.step * 3
                        y: detail.step * 2
                        width: parent.width - detail.step * 6
                        spacing: detail.step * 2
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 1
                            QQC2.Label { text: "No summary"; font.bold: true }
                            QQC2.Label {
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                text: detail.item.digestProblem || ""
                                color: detail.quiet
                            }
                        }
                        QQC2.Button { objectName: "inboxDigestRetry"; text: "Try again"; icon.name: "view-refresh"; onClicked: app.reader.retrySummary() }
                    }
                }
                Item { width: 1; height: detail.step * 2 }
                Repeater {
                    model: app.reader.blocks
                    InboxBlock { width: page.width }
                }
                // A very long item comes in parts; this says that there is more.
                Item { visible: more.visible; width: 1; height: detail.step * 3 }
                QQC2.Button {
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
}
