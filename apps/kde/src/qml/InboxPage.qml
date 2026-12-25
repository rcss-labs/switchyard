import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Inbox: sources, filters, items, "Send to agent" (design 12.4 screen 1).
Item {
    id: page
    signal sendToAgent(var item)
    signal startSeveral(var items)
    /// The items picked for one action on several, and where a Shift click starts.
    property var picked: []
    property string anchorId: ""
    readonly property bool several: picked.length > 1
    function toggle(id) {
        const next = picked.filter(i => i !== id)
        if (next.length === picked.length) next.push(id)
        picked = next
        anchorId = id
    }
    function pick(id, modifiers) {
        if (modifiers & Qt.ShiftModifier) {
            const all = []
            for (let i = 0; i < list.count; ++i) all.push(app.inbox.get(i).itemId)
            const from = all.indexOf(anchorId || list.chosenId), to = all.indexOf(id)
            if (from >= 0 && to >= 0) picked = all.slice(Math.min(from, to), Math.max(from, to) + 1)
            return
        }
        // The first Ctrl click adds to the one that is chosen.
        if (picked.length === 0 && list.chosenId !== "" && list.chosenId !== id) picked = [list.chosenId]
        toggle(id)
    }
    /// What is gone from the list (dismissed, filtered) is not picked any more.
    function prunePicked() {
        const next = picked.filter(id => listHas(id))
        if (next.length !== picked.length) picked = next
    }
    Keys.onEscapePressed: (event) => { event.accepted = picked.length > 0; picked = [] }
    signal openSettings(string name)
    property string sourceFilter: app.inboxFilter.source || ""
    property bool unseenOnly: app.inboxFilter.unseenOnly === true
    property bool showDismissed: app.inboxFilter.showDismissed === true
    property var refreshErrors: []
    property bool refreshing: false
    property string actionError: ""
    readonly property bool noSources: !app.settings.enabled_sources || app.settings.enabled_sources.length === 0

    function applyFilters() { app.setInboxFilter(sourceFilter, unseenOnly, showDismissed) }
    onSourceFilterChanged: applyFilters()
    onUnseenOnlyChanged: applyFilters()
    onShowDismissedChanged: applyFilters()

    /// Chooses an item from elsewhere; a filter that hides it goes.
    function reveal(id) {
        if (!listHas(id)) { sourceFilter = ""; unseenOnly = false; applyFilters() }
        list.choose(id)
        app.reader.open(id)
    }
    /// The ids as listed when the chosen one was last among them: where to go on when it leaves.
    property var order: []
    property string lastChosen: ""
    // An item with an agent on it is not to be started again.
    Connections {
        target: app.startPlan
        function onStarted(item) { page.picked = page.picked.filter(other => other !== item) }
    }
    function refreshChosen() {
        if (listHas(list.chosenId)) {
            const ids = []
            for (let i = 0; i < list.count; ++i) ids.push(app.inbox.get(i).itemId)
            order = ids
            lastChosen = list.chosenId
            app.holdInboxItem(list.chosenId)
        }
        app.reader.show(list.chosenId)
        dismissible = shownUndismissed()
    }
    /// The next one still listed, else the one above, else the first.
    function neighbour(id) {
        const at = order.indexOf(id)
        if (at >= 0) {
            const near = order.slice(at + 1).concat(order.slice(0, at).reverse()).find(other => listHas(other))
            if (near) return near
        }
        return list.count > 0 ? app.inbox.get(0).itemId || "" : "" // empty while the list is being replaced
    }
    /// The items on screen that "Dismiss all" would dismiss.
    property var dismissible: []
    function shownUndismissed() {
        const ids = []
        for (let i = 0; i < list.count; ++i) { const item = app.inbox.get(i); if (item.itemId && !item.dismissed) ids.push(item.itemId) }
        return ids
    }
    function listHas(id) { for (let i = 0; i < list.count; ++i) if (app.inbox.get(i).itemId === id) return true; return false }
    function ensureChosen() {
        if (list.chosenId === "" || !listHas(list.chosenId)) list.chosenId = neighbour(list.chosenId || lastChosen)
        refreshChosen()
    }

    function refresh() {
        refreshing = true
        app.call("inbox.refresh", {}, function(ok, r, m) {
            refreshing = false
            if (!ok) { actionError = m; return }
            actionError = ""
            refreshErrors = r.errors || []
        })
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Sources that are on and need the owner. An empty inbox never hides them.
        Rectangle {
            Layout.fillWidth: true
            visible: app.connectors.problems.length > 0
            implicitHeight: problemRows.implicitHeight + Kirigami.Units.smallSpacing * 2
            color: Qt.alpha(Brand.signalOrange, 0.12)
            ColumnLayout {
                id: problemRows
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Kirigami.Units.largeSpacing; rightMargin: Kirigami.Units.largeSpacing }
                spacing: Kirigami.Units.smallSpacing
                Repeater {
                    model: app.connectors.problems
                    RowLayout {
                        id: problem
                        required property var modelData
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing
                        QQC2.Label { text: "\u25b2"; color: Brand.status(Kirigami.Theme.backgroundColor.hslLightness < 0.5).problem; Accessible.ignored: true }
                        QQC2.Label {
                            objectName: "sourceProblem-" + problem.modelData.service
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            maximumLineCount: 3
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            text: problem.modelData.line
                        }
                        QQC2.Button {
                            objectName: "sourceProblemButton-" + problem.modelData.service
                            text: problem.modelData.button
                            onClicked: { app.connectors.focus(problem.modelData.service); page.openSettings("sources") }
                        }
                    }
                }
            }
        }
        Flow {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading { level: 2; text: "Inbox" }
            Repeater {
                model: [{ id: "", label: "All" }, { id: "jira", label: "Jira" }, { id: "github", label: "GitHub" }, { id: "slack", label: "Slack" }]
                QQC2.ToolButton {
                    required property var modelData
                    text: modelData.label
                    checkable: true
                    checked: page.sourceFilter === modelData.id
                    autoExclusive: true
                    onClicked: page.sourceFilter = modelData.id
                }
            }
            QQC2.CheckBox { text: "Unseen only"; checked: page.unseenOnly; onToggled: page.unseenOnly = checked }
            QQC2.CheckBox { text: "Show dismissed"; checked: page.showDismissed; onToggled: page.showDismissed = checked }
            Kirigami.SearchField { width: Kirigami.Units.gridUnit * 14; placeholderText: "Search inbox"; onTextChanged: app.inbox.searchText = text }
            QQC2.Button {
                text: page.refreshing ? "Refreshing..." : "Refresh"
                icon.name: "view-refresh"
                enabled: !page.refreshing
                onClicked: page.refresh()
            }
            QQC2.Button {
                objectName: "dismissAllButton"
                text: "Dismiss all"
                icon.name: "edit-clear-all"
                enabled: page.dismissible.length > 0
                onClicked: dismissAll.ask(page.shownUndismissed())
            }
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: app.loadErrors.inbox !== undefined
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load the inbox: " + app.loadErrors.inbox)
            actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshInbox() }
        }
        Kirigami.InlineMessage {
            objectName: "inboxActionError"
            Layout.fillWidth: true
            visible: page.actionError !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText(page.actionError)
            showCloseButton: true
            onVisibleChanged: if (!visible) page.actionError = ""
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: page.refreshErrors.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText("Some sources failed to refresh:\n" + page.refreshErrors.join("\n"))
            showCloseButton: true
        }
        Kirigami.Separator { Layout.fillWidth: true }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            ListView {
                id: list
                objectName: "inboxList"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: page.width * 0.42
                Layout.minimumWidth: Kirigami.Units.gridUnit * 14
                clip: true
                model: app.inbox
                currentIndex: -1
                QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
                // The first item is chosen (and shown) as soon as there is one; reading it does not mark it seen.
                property string chosenId: ""
                function choose(id) { chosenId = id; page.refreshChosen() }
                onCountChanged: page.ensureChosen()
                delegate: InboxRow {
                    width: ListView.view.width
                    highlighted: page.several ? picked : list.chosenId === itemId
                    picking: page.picked.length > 0
                    picked: page.picked.indexOf(itemId) >= 0
                    onPickToggled: { forceActiveFocus(); page.toggle(itemId) }
                    onPickClicked: (modifiers) => { forceActiveFocus(); page.pick(itemId, modifiers) }
                    onClicked: { page.picked = []; page.anchorId = itemId; list.choose(itemId); app.reader.open(itemId) }
                    onOpenLink: { list.choose(itemId); app.reader.open(itemId); app.openWebLink(url) }
                }
                // A row that changed its place reaches the view as a new layout of the whole list, which loses the
                // scroll position: the rows in sight are noted before it and one of them is put back where it was.
                property var held: []
                property bool heldTop: true
                function holdPlace() {
                    held = []
                    heldTop = atYBeginning
                    for (let i = indexAt(1, contentY + 1); i >= 0 && i < count; ++i) {
                        const row = itemAtIndex(i)
                        if (!row || row.y >= contentY + height) break
                        held.push({ id: row.itemId, from: i, offset: row.y - contentY })
                    }
                }
                function keepPlace() {
                    forceLayout()
                    if (heldTop) return positionViewAtBeginning()
                    const at = ({})
                    for (let i = 0; i < count; ++i) at[app.inbox.get(i).itemId] = i
                    // The one that shifted like most of them: the others are those that changed their place.
                    const shifts = held.filter(h => at[h.id] !== undefined).map(h => ({ to: at[h.id], by: at[h.id] - h.from, offset: h.offset }))
                    const alike = (s) => shifts.filter(o => o.by === s.by).length
                    const anchor = shifts.reduce((best, s) => !best || alike(s) > alike(best) ? s : best, null)
                    if (!anchor) return
                    positionViewAtIndex(anchor.to, ListView.Beginning)
                    forceLayout()
                    contentY -= anchor.offset
                    returnToBounds()
                }
                Connections {
                    target: app.inbox
                    function onLayoutAboutToBeChanged() { list.holdPlace() }
                    // The view takes the change after this handler does.
                    function onLayoutChanged() { Qt.callLater(list.keepPlace) }
                    function onDataChanged() { page.refreshChosen() }
                    function onModelReset() { page.ensureChosen(); page.prunePicked() }
                    function onRowsInserted() { page.ensureChosen() }
                    function onRowsRemoved() { page.ensureChosen(); page.prunePicked() }
                }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 6
                visible: list.count === 0 && app.loadErrors.inbox === undefined
                icon.name: page.noSources ? "configure" : "mail-folder-inbox"
                text: page.noSources ? "No sources enabled"
                    : (app.inbox.searchText !== "" || page.sourceFilter !== "" || page.unseenOnly) ? "Nothing matches these filters"
                    : "The inbox is empty"
                explanation: page.noSources ? "Enable Jira, GitHub or Slack in Settings to see assigned tickets, review requests and marked Slack messages here."
                    : "New Jira tickets, GitHub review requests and marked Slack messages show up here. Nothing starts until you send an item to an agent."
                helpfulAction: page.noSources ? sourcesAction : refreshAction
                Kirigami.Action { id: sourcesAction; text: "Open Sources settings"; icon.name: "configure"; onTriggered: page.openSettings("sources") }
                Kirigami.Action { id: refreshAction; text: "Refresh now"; icon.name: "view-refresh"; onTriggered: page.refresh() }
            }
            }
            Kirigami.Separator { Layout.fillHeight: true; visible: page.width >= Kirigami.Units.gridUnit * 30 }
            // Several picked: what can be done with them together, in the place of the detail.
            Item {
                objectName: "inboxSelected"
                visible: page.several
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: page.width * 0.58
                readonly property var free: page.picked.filter(id => !app.inboxItem(id).sessionId)
                ColumnLayout {
                    anchors.centerIn: parent
                    spacing: Kirigami.Units.largeSpacing
                    Kirigami.Heading { level: 2; objectName: "inboxSelectedCount"; Layout.alignment: Qt.AlignHCenter; text: page.picked.length + " selected" }
                    PrimaryButton {
                        objectName: "startSeveral"
                        Layout.alignment: Qt.AlignHCenter
                        readonly property int count: parent.parent.free.length
                        text: count === 1 ? "Start 1 agent" : "Start " + count + " agents"
                        icon.name: "media-playback-start"
                        enabled: count > 0
                        onClicked: page.startSeveral(page.picked)
                    }
                    QQC2.Button {
                        objectName: "dismissSeveral"
                        Layout.alignment: Qt.AlignHCenter
                        text: "Dismiss"
                        icon.name: "dialog-close"
                        onClicked: { app.putAway(page.picked); app.call("inbox.dismiss_many", { ids: page.picked }, function(ok, r, m) { if (ok) page.picked = []; else page.actionError = m }) }
                    }
                    QQC2.Button { Layout.alignment: Qt.AlignHCenter; flat: true; text: "Clear selection"; onClicked: page.picked = [] }
                }
            }
            InboxDetail {
                id: detail
                visible: !page.several && page.width >= Kirigami.Units.gridUnit * 30
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: page.width * 0.58
                Layout.minimumWidth: 0
                onSend: (item) => page.sendToAgent(item)
                onFailed: (message) => page.actionError = message
                // Only what can be seen counts as looked at; also when the app starts on another screen.
                onVisibleChanged: app.reader.setOnScreen(visible)
                Component.onCompleted: app.reader.setOnScreen(visible)
            }
        }
    }

    SyDialog {
        id: dismissAll
        objectName: "dismissAllDialog"
        /// Taken when the question opens: an item that arrives while it is open is not dismissed.
        property var ids: []
        function ask(shown) { ids = shown; open() }
        title: ids.length === 1 ? "Dismiss 1 item?" : "Dismiss " + ids.length + " items?"
        onOpened: dismissButtons.focusCancel()
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label {
                objectName: "dismissAllMessage"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Only the items shown now are dismissed. You can still see them with Show dismissed."
            }
            DialogButtons {
                id: dismissButtons
                objectName: "dismissAllButtons"
                acceptText: "Dismiss"
                onRejected: dismissAll.close()
                onAccepted: {
                    dismissAll.close()
                    app.putAway(dismissAll.ids)
                    app.call("inbox.dismiss_many", { ids: dismissAll.ids }, function(ok, r, m) { if (!ok) page.actionError = m })
                }
            }
        }
    }
}
