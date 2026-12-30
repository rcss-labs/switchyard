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
    /// A Core from before Yumdrake is not told about it.
    readonly property bool yumdrake: app.connectors.yumdrake
    // The failed runs are the owner's own, unless they asked for everybody's.
    readonly property string whose: app.settings.yumdrake_everyone === true ? "" : "your "
    // A filter kept from a newer Core would leave the list empty with no button to lift it.
    readonly property bool filterGone: !yumdrake && sourceFilter === "yumdrake" && (app.connectors.cards["github"] || {}).loaded === true
    onFilterGoneChanged: if (filterGone) sourceFilter = ""
    /// The same for AWS.
    readonly property bool aws: app.connectors.aws
    readonly property bool awsSource: app.connectors.awsSource
    readonly property bool awsFilterGone: app.connectors.awsGone && sourceFilter === "aws"
    onAwsFilterGoneChanged: if (awsFilterGone) Qt.callLater(() => page.sourceFilter = "")
    readonly property var logins: app.connectors.awsLogins
    // Expired logins are one source that needs the owner, however many commands renew them.
    readonly property int needs: app.connectors.problems.length + (logins.length > 0 ? 1 : 0)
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

    /// When the sources were last asked from this page, for the header's line.
    property var refreshedAt
    property int minute: 0
    Timer { interval: 30000; repeat: true; running: page.visible; onTriggered: page.minute++ }
    readonly property string context: {
        const count = list.count, again = minute
        if (app.loadErrors.inbox !== undefined) return "The inbox could not be loaded"
        if (needs > 0) return needs === 1 ? "A source needs you" : needs + " sources need you"
        if (noSources) return "No source is on"
        const items = count === 1 ? "1 item" : count + " items"
        return refreshedAt ? items + ", checked " + app.formatTime(refreshedAt) : items
    }

    function refresh() {
        refreshing = true
        app.call("inbox.refresh", {}, function(ok, r, m) {
            refreshing = false
            if (!ok) { actionError = m; return }
            actionError = ""
            refreshedAt = new Date()
            refreshErrors = r.errors || []
        })
    }

    Rectangle { anchors.fill: parent; color: Look.page }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        PageHeader {
            title: "Inbox"
            sub: page.context
            ActionButton {
                text: page.refreshing ? "Refreshing..." : "Refresh"
                icon.name: "view-refresh"
                enabled: !page.refreshing
                onClicked: page.refresh()
            }
            ActionButton {
                objectName: "dismissAllButton"
                text: "Dismiss all"
                icon.name: "edit-clear-all"
                enabled: page.dismissible.length > 0
                onClicked: dismissAll.ask(page.shownUndismissed())
            }
        }
        HoldRow {
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.m
            onSettingsRequested: { app.connectors.focus("calendar"); page.openSettings("sources") }
        }
        // Filters: one row, and the search on its own row where the rest leaves it no room.
        Flow {
            id: filters
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.m
            Layout.bottomMargin: Look.m
            spacing: Look.l
            Segments {
                id: sources
                prefix: "inboxSource-"
                options: [{ id: "", label: "All" }, { id: "jira", label: "Jira" }, { id: "github", label: "GitHub" }, { id: "slack", label: "Slack" }].concat(page.yumdrake ? [{ id: "yumdrake", label: "Yumdrake" }] : [], page.awsSource ? [{ id: "aws", label: "AWS" }] : [])
                current: page.sourceFilter
                onPicked: (id) => page.sourceFilter = id
            }
            Row {
                id: toggles
                height: Look.control
                spacing: Look.l
                component Filter: Row {
                    property alias text: name.text
                    property alias checked: toggle.checked
                    signal toggled()
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Look.s
                    Toggle { id: toggle; anchors.verticalCenter: parent.verticalCenter; Accessible.name: name.text; onToggled: parent.toggled() }
                    Words {
                        id: name
                        anchors.verticalCenter: parent.verticalCenter
                        TapHandler { onTapped: { toggle.toggle(); toggle.toggled() } }
                    }
                }
                Filter { objectName: "inboxUnseenOnly"; text: "Unseen only"; checked: page.unseenOnly; onToggled: page.unseenOnly = checked }
                Filter { objectName: "inboxShowDismissed"; text: "Show dismissed"; checked: page.showDismissed; onToggled: page.showDismissed = checked }
            }
            EntryField {
                id: search
                readonly property real rest: filters.width - sources.width - toggles.width - filters.spacing * 2
                width: rest >= Look.size(180) ? rest : filters.width
                iconName: "search"
                placeholderText: "Search inbox"
                Accessible.name: placeholderText
                rightPadding: text !== "" ? Look.control : Look.m
                onTextChanged: app.inbox.searchText = text
                Keys.onEscapePressed: (event) => { event.accepted = text !== ""; text = "" }
                ActionButton {
                    anchors { right: parent.right; verticalCenter: parent.verticalCenter; rightMargin: 2 }
                    height: parent.height - 4
                    width: height
                    visible: search.text !== ""
                    kind: "ghost"
                    icon.name: "edit-clear"
                    tip: "Clear the search"
                    onClicked: search.text = ""
                }
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }

        // Sources that are on and need the owner. An empty inbox never hides them.
        Rectangle {
            objectName: "sourceProblems"
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.m
            visible: page.needs > 0
            implicitHeight: problemRows.implicitHeight + Look.m * 2
            radius: Look.radius
            color: Look.toneWash("attention")
            ColumnLayout {
                id: problemRows
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.l; rightMargin: Look.m }
                spacing: Look.s
                // One row for each command that renews an expired AWS login.
                Repeater {
                    model: page.logins.length
                    RowLayout {
                        id: login
                        required property int index
                        readonly property var info: page.logins[index] || ({ command: "", line: "" })
                        Layout.fillWidth: true
                        spacing: Look.m
                        Words { text: "\u25b2"; color: Look.toneInk("attention"); Accessible.ignored: true }
                        CommandText {
                            objectName: "awsLogin-" + login.index
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            // The sentence ends with the command.
                            before: login.info.line.slice(0, login.info.line.length - login.info.command.length).trim()
                            command: login.info.command
                        }
                        ActionButton {
                            objectName: "awsLoginCopy-" + login.index
                            text: "Copy command"
                            Accessible.name: "Copy command: " + login.info.command
                            onClicked: app.connectors.copyCommand(login.info.command)
                        }
                    }
                }
                Repeater {
                    model: app.connectors.problems
                    RowLayout {
                        id: problem
                        required property var modelData
                        Layout.fillWidth: true
                        spacing: Look.m
                        Words { text: "\u25b2"; color: Look.toneInk("attention"); Accessible.ignored: true }
                        Words {
                            objectName: "sourceProblem-" + problem.modelData.service
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            maximumLineCount: 3
                            elide: Text.ElideRight
                            text: problem.modelData.line
                        }
                        ActionButton {
                            objectName: "sourceProblemButton-" + problem.modelData.service
                            text: problem.modelData.button
                            onClicked: { app.connectors.focus(problem.modelData.service); page.openSettings("sources") }
                        }
                    }
                }
            }
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl; Layout.rightMargin: Look.xl; Layout.topMargin: Look.m
            visible: app.loadErrors.inbox !== undefined
            type: Kirigami.MessageType.Error
            text: app.plainText("Could not load the inbox: " + app.loadErrors.inbox)
            actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshInbox() }
        }
        ClosableMessage {
            objectName: "inboxActionError"
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl; Layout.rightMargin: Look.xl; Layout.topMargin: Look.m
            visible: page.actionError !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText(page.actionError)
            onDismissed: page.actionError = ""
        }
        ClosableMessage {
            objectName: "inboxRefreshErrors"
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl; Layout.rightMargin: Look.xl; Layout.topMargin: Look.m
            visible: page.refreshErrors.length > 0
            type: Kirigami.MessageType.Warning
            text: app.plainText("Some sources failed to refresh:\n" + page.refreshErrors.join("\n"))
            onDismissed: page.refreshErrors = []
        }
        // Under a banner the list and the detail start below a line of their own.
        Rectangle {
            Layout.fillWidth: true
            Layout.topMargin: Look.m
            implicitHeight: 1
            color: Look.line
            visible: page.needs > 0 || app.loadErrors.inbox !== undefined || page.actionError !== "" || page.refreshErrors.length > 0
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            ListView {
                id: list
                objectName: "inboxList"
                Layout.topMargin: Look.s
                Layout.fillWidth: !detailShown
                Layout.fillHeight: true
                readonly property bool detailShown: page.width >= Look.size(540)
                Layout.preferredWidth: Math.round(Math.max(Look.size(300), Math.min(Look.size(400), page.width * 0.4)))
                clip: true
                model: app.inbox
                currentIndex: -1
                QQC2.ScrollBar.vertical: ThinBar {}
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
                /// Several rows may move in one reading; only what was in sight before the first of them counts.
                property bool holding: false
                function holdPlace() {
                    if (holding) return
                    holding = true
                    held = []
                    heldTop = atYBeginning
                    for (let i = indexAt(1, contentY + 1); i >= 0 && i < count; ++i) {
                        const row = itemAtIndex(i)
                        if (!row || row.y >= contentY + height) break
                        held.push({ id: row.itemId, from: i, offset: row.y - contentY })
                    }
                }
                /// The view took a new layout, and its place is not put back yet.
                property bool placeLost: false
                function keepPlace() {
                    if (!placeLost) return
                    placeLost = false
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
                /// The rows get their height when they are painted: until then the places noted first stay the right ones.
                function letGo() {
                    keepPlace()
                    holding = false
                }
                Connections {
                    target: app.inbox
                    function onLayoutAboutToBeChanged() { list.holdPlace() }
                    // The view takes the change after this handler does. A frame may be painted before the later call.
                    function onLayoutChanged() { list.placeLost = true; Qt.callLater(list.letGo) }
                    // The model ends every reading and every move with this, when the view has taken all of them: the
                    // place is put back here, before anything can be painted.
                    function onDataChanged() { list.keepPlace(); page.refreshChosen() }
                    function onModelReset() { page.ensureChosen(); page.prunePicked() }
                    function onRowsInserted() { page.ensureChosen() }
                    function onRowsRemoved() { page.ensureChosen(); page.prunePicked() }
                }
            EmptyNote {
                anchors.centerIn: parent
                width: parent.width - Look.xl * 2
                visible: list.count === 0 && app.loadErrors.inbox === undefined
                iconName: page.noSources ? "configure" : "mail-folder-inbox"
                title: page.noSources ? "No sources enabled"
                    : (app.inbox.searchText !== "" || page.sourceFilter !== "" || page.unseenOnly) ? "Nothing matches these filters"
                    : "The inbox is empty"
                text: page.aws
                    ? (page.noSources ? "Enable Jira, GitHub, Slack, Yumdrake or AWS in Settings to see assigned tickets, review requests, marked Slack messages, " + page.whose + "failed runs, alarms and unusual costs here."
                                      : "New Jira tickets, GitHub review requests, marked Slack messages, " + page.whose + "failed Yumdrake runs and AWS alarms and unusual costs show up here. Nothing starts until you send an item to an agent.")
                    : page.noSources
                    ? (page.yumdrake ? "Enable Jira, GitHub, Slack or Yumdrake in Settings to see assigned tickets, review requests, marked Slack messages and " + page.whose + "failed runs here."
                                     : "Enable Jira, GitHub or Slack in Settings to see assigned tickets, review requests and marked Slack messages here.")
                    : (page.yumdrake ? "New Jira tickets, GitHub review requests, marked Slack messages and " + page.whose + "failed Yumdrake runs show up here. Nothing starts until you send an item to an agent."
                                     : "New Jira tickets, GitHub review requests and marked Slack messages show up here. Nothing starts until you send an item to an agent.")
                ActionButton {
                    text: page.noSources ? "Open Sources settings" : "Refresh now"
                    icon.name: page.noSources ? "configure" : "view-refresh"
                    onClicked: page.noSources ? page.openSettings("sources") : page.refresh()
                }
            }
            }
            Rectangle { Layout.fillHeight: true; implicitWidth: 1; color: Look.line; visible: list.detailShown }
            // Several picked: what can be done with them together, in the place of the detail.
            Item {
                objectName: "inboxSelected"
                visible: page.several
                Layout.fillWidth: true
                Layout.fillHeight: true
                readonly property var free: page.picked.filter(id => !app.inboxItem(id).sessionId)
                ColumnLayout {
                    anchors.centerIn: parent
                    spacing: Look.m
                    Words { objectName: "inboxSelectedCount"; Layout.alignment: Qt.AlignHCenter; text: page.picked.length + " selected"; font.pixelSize: Look.size(20); font.weight: Font.DemiBold }
                    ActionButton {
                        kind: "primary"
                        objectName: "startSeveral"
                        Layout.alignment: Qt.AlignHCenter
                        readonly property int count: parent.parent.free.length
                        text: count === 1 ? "Start 1 agent" : "Start " + count + " agents"
                        icon.name: "media-playback-start"
                        enabled: count > 0
                        onClicked: page.startSeveral(page.picked)
                    }
                    ActionButton {
                        objectName: "dismissSeveral"
                        Layout.alignment: Qt.AlignHCenter
                        text: "Dismiss"
                        icon.name: "dialog-close"
                        onClicked: { app.putAway(page.picked); app.call("inbox.dismiss_many", { ids: page.picked }, function(ok, r, m) { if (ok) page.picked = []; else page.actionError = m }) }
                    }
                    ActionButton { Layout.alignment: Qt.AlignHCenter; kind: "ghost"; text: "Clear selection"; onClicked: page.picked = [] }
                }
            }
            InboxDetail {
                id: detail
                visible: !page.several && list.detailShown
                Layout.fillWidth: true
                Layout.fillHeight: true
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
            spacing: Look.l
            Words {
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
