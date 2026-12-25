import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import QtQuick.Templates as T

/// Plan: everything that is ordered, what is done, what runs, what waits and for whom (docs/api.md, "Plan").
Rectangle {
    id: page
    objectName: "planPage"
    color: Look.page
    readonly property var plan: app.plan
    /// The agents stand beside what is shown; else they are a drop-down above it.
    readonly property bool columns: width >= Look.size(760)
    /// Room for what stands beside the whole plan.
    readonly property bool wide: content.width >= Kirigami.Units.gridUnit * 56
    readonly property bool all: plan.chosen === "all" || plan.chosen === ""
    property bool listingChanges: false
    Accessible.name: "Plan"

    onVisibleChanged: if (visible) focusFirst()
    function focusFirst() { if (columns) agents.forceActiveFocus(); else agentChoice.forceActiveFocus() }

    function pick(index) { list.currentIndex = index; list.forceActiveFocus() }
    function show(goal, step) {
        const row = plan.reveal(goal, step)
        if (row < 0) return
        list.currentIndex = row
        list.positionViewAtIndex(row, ListView.Center)
    }
    function go(state) {
        const row = plan.next(state)
        if (row < 0) return
        list.currentIndex = row
        list.positionViewAtIndex(row, ListView.Center)
    }
    function chooseAgent(title, agents, done) { chooser.offer(title, agents.map(a => ({ id: a.id, title: a.name })), done) }
    function askName(title, was, done) { naming.ask(title, was, done) }
    function menuFor(row) {
        const items = []
        const add = (title, run) => items.push({ id: items.length, title: title, run: run })
        if (row.kind === "step") {
            for (const s of [["done", "done"], ["running", "running"], ["waiting", "waiting"], ["failed", "failed"], ["skipped", "skipped"], ["todo", "to come"]])
                add("Set by hand: " + s[1], () => plan.edit({ op: "set_step", goal: row.goal, step: row.step, state: s[0] }))
            add("Back to what is known", () => plan.edit({ op: "set_step", goal: row.goal, step: row.step, state: null }))
        } else {
            add("Rename…", () => askName("Rename", row.title, (t) => plan.edit({ op: "rename", id: row.id, title: t })))
            add("Move up", () => plan.shift(row.id, -1))
            add("Move down", () => plan.shift(row.id, 1))
            if (row.kind === "group")
                add("New goal here…", () => askName("New goal", "", (t) => plan.edit({ op: "add_goal", group: row.id, title: t })))
            else {
                add("Move to a group…", () => chooser.offer("Move to a group", plan.groups, (id) => plan.drop(row.id, "g:" + id)))
                if (row.sessions.length > 0) {
                    add("Let its agent work on a goal…", () => chooser.offer("Work on which goal", plan.goals.filter(g => g.id !== row.id), (id) => plan.drop(row.id, "o:" + id)))
                    for (const s of row.sessions)
                        if (row.owner) add("Take " + s.name + " off this goal", () => plan.edit({ op: "unassign", session_id: s.id }))
                }
                add(row.hidden ? "Show again" : "Hide", () => plan.edit({ op: row.hidden ? "show" : "hide", id: row.id }))
            }
            if (row.owner) add("Delete", () => plan.edit({ op: "delete", id: row.id }))
        }
        chooser.offer(row.title, items, (id) => items[id].run())
    }

    component Muted: Words { quiet: true; wrapMode: Text.Wrap }

    component Waits: ColumnLayout {
        spacing: Look.s
        visible: page.plan.waits.length > 0
        RowLayout {
            spacing: Look.s
            Words { text: "Waits for you"; font.pixelSize: Look.size(15); font.weight: Font.DemiBold }
            Badge { text: page.plan.waits.length }
        }
        Repeater {
            model: page.plan.waits
            Rectangle {
                id: wait
                required property var modelData
                objectName: "planWait_" + modelData.kind
                Layout.fillWidth: true
                implicitHeight: waitBody.implicitHeight + Look.l * 2
                radius: Look.cardRadius
                color: Look.card
                border.color: Qt.alpha(Brand.signalOrange, 0.6)
                TapHandler { enabled: wait.modelData.action === "Show"; onTapped: page.show(wait.modelData.goal, wait.modelData.step) }
                ColumnLayout {
                    id: waitBody
                    anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Look.l }
                    spacing: Look.xs
                    Words { Layout.fillWidth: true; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; font.weight: Font.DemiBold; text: wait.modelData.title }
                    Words { Layout.fillWidth: true; visible: text !== ""; wrapMode: Text.Wrap; maximumLineCount: 3; elide: Text.ElideRight; text: wait.modelData.text }
                    RowLayout {
                        Muted {
                            Layout.fillWidth: true
                            Layout.preferredWidth: 0
                            elide: Text.ElideRight
                            wrapMode: Text.NoWrap
                            text: wait.modelData.agent
                        }
                        Muted { text: wait.modelData.since; wrapMode: Text.NoWrap }
                        ActionButton {
                            objectName: "planWaitDo"
                            visible: wait.modelData.action !== ""
                            text: wait.modelData.action
                            Accessible.name: wait.modelData.action + ": " + wait.modelData.title
                            onClicked: {
                                if (wait.modelData.kind === "question") page.plan.answer(wait.modelData.session)
                                else if (wait.modelData.kind === "pull") page.plan.openPull(wait.modelData.session, wait.modelData.url)
                                else page.show(wait.modelData.goal, wait.modelData.step)
                            }
                        }
                    }
                    Muted { Layout.fillWidth: true; visible: text !== ""; text: wait.modelData.why }
                }
            }
        }
    }

    component Sources: ColumnLayout {
        visible: page.plan.sources.length > 0
        spacing: Look.xs
        Words { text: "Where a step comes from"; font.weight: Font.DemiBold }
        Repeater {
            model: page.plan.sources
            Muted { required property var modelData; text: modelData.source + " \u00b7 " + modelData.count }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            objectName: "planHeader"
            title: "Plan"
            sub: page.all ? "Everything that is ordered, and what waits for you" : "One agent at a time"
            ActionButton {
                visible: page.all
                objectName: "planNewGroup"
                text: "New group\u2026"
                icon.name: "list-add"
                onClicked: page.askName("New group", "", (t) => page.plan.edit({ op: "add_group", title: t }))
            }
        }
        Dropdown {
            id: agentChoice
            objectName: "planAgentChoice"
            visible: !page.columns && count > 0
            Layout.fillWidth: true
            Layout.margins: Look.m
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Accessible.name: "Agent"
            model: page.plan.agentChoices
            textRole: "label"
            function sync() { currentIndex = page.plan.agentChoices.findIndex(c => c.id === page.plan.chosen) }
            onModelChanged: sync()
            onActivated: (index) => page.plan.choose(page.plan.agentChoices[index].id)
            Connections { target: page.plan; function onChanged() { agentChoice.sync() } }
        }
        RowLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        spacing: 0
        PlanAgents {
            id: agents
            visible: page.columns
            Layout.preferredWidth: Look.size(272)
            Layout.fillHeight: true
        }
        Item {
        id: content
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.preferredWidth: 0
        // Sees every press without taking it: who clicks here has read what is here.
        Item {
            anchors.fill: parent
            z: 1
            PointHandler { onActiveChanged: if (active) page.plan.keep() }
        }
        ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PlanAgent {
            visible: !page.all
            screen: page
            Layout.fillWidth: true
            Layout.fillHeight: true
        }
        FilterBar {
            visible: page.all
            ToggleOption { objectName: "planShowFinished"; text: "Show finished"; checked: page.plan.showFinished; onToggled: page.plan.showFinished = checked }
            Item { width: Look.s; height: 1 }
            ToggleOption { objectName: "planShowHidden"; text: "Show hidden"; checked: page.plan.showHidden; onToggled: page.plan.showHidden = checked }
            Item { width: Look.s; height: 1 }
            Words { objectName: "planSummary"; visible: page.wide; height: Look.control; verticalAlignment: Text.AlignVCenter; text: page.plan.summary; quiet: true }
        }
        RowLayout {
            visible: page.all
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: page.wide ? 0 : Look.xl
            spacing: Look.l
            Item { Layout.fillWidth: true; Layout.preferredWidth: 0 }

        ListView {
            id: list
            objectName: "planList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            // A reading column, with room for its scroll bar.
            Layout.preferredWidth: 860 + Look.m
            Layout.maximumWidth: 860 + Look.m
            clip: true
            topMargin: 0
            bottomMargin: Look.xl
            model: page.plan.rows
            reuseItems: false
            currentIndex: -1
            keyNavigationEnabled: true
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
            onMovementStarted: page.plan.keep()
            onCurrentIndexChanged: if (activeFocus && currentIndex >= 0) page.plan.keep()
            function act(toggleOnly) {
                const row = page.plan.rows.at(currentIndex)
                if (row.kind === "goal") page.plan.toggle(row.id)
                else if (row.kind === "done") page.plan.unfold(row.goal)
                else if (row.kind === "step" && !toggleOnly) page.plan.open(row.goal, row.step)
            }
            Keys.onReturnPressed: act(false)
            Keys.onEnterPressed: act(false)
            Keys.onSpacePressed: act(true)
            Keys.onMenuPressed: if (currentIndex >= 0 && page.plan.rows.at(currentIndex).kind !== "done") page.menuFor(page.plan.rows.at(currentIndex))
            delegate: PlanGoal {
                width: list.width - Look.m
                screen: page
                current: ListView.isCurrentItem && list.activeFocus
            }

            header: ColumnLayout {
                width: list.width - Look.m
                spacing: Look.m
                // A list keeps its place when its header grows: whoever stands at the top keeps seeing the top.
                property real before: 0
                // The room above, inside the header: a margin of the list is lost when it goes to its beginning.
                Item { implicitHeight: Look.m }
                onHeightChanged: {
                    if (Math.abs(list.contentY + before + list.topMargin) < 2) Qt.callLater(list.positionViewAtBeginning)
                    before = height
                }
                RowLayout {
                    Layout.fillWidth: true
                    visible: page.plan.loaded
                    spacing: Look.s
                    Repeater {
                        model: [["done", "done"], ["running", "running"], ["waiting", "waiting"], ["failed", "failed"], ["todo", "to come"]]
                        QQC2.AbstractButton {
                            id: tile
                            required property var modelData
                            readonly property int number: page.plan.counts[modelData[0]] || 0
                            objectName: "planCount_" + modelData[0]
                            Layout.fillWidth: true
                            Layout.preferredWidth: 1
                            enabled: number > 0
                            focusPolicy: Qt.StrongFocus
                            Accessible.name: number + " " + modelData[1] + ", go to the next"
                            onClicked: page.go(modelData[0])
                            padding: Look.s
                            background: Rectangle {
                                radius: Look.cardRadius
                                color: tile.hovered ? Look.hover : Look.card
                                border.color: tile.visualFocus ? Look.focus : Look.line
                                border.width: tile.visualFocus ? 2 : 1
                            }
                            contentItem: ColumnLayout {
                                spacing: 0
                                Words { Layout.alignment: Qt.AlignHCenter; text: tile.number; font.pixelSize: Look.size(22); font.weight: Font.DemiBold }
                                Words { Layout.alignment: Qt.AlignHCenter; text: tile.modelData[1]; quiet: true }
                            }
                        }
                    }
                }
                Muted { objectName: "planStale"; visible: text !== ""; text: page.plan.staleLine }
                Muted { visible: text !== ""; text: page.plan.otherCounts }
                RowLayout {
                    Layout.fillWidth: true
                    visible: page.plan.sinceLine !== ""
                    Words {
                        objectName: "planSince"
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: page.plan.sinceLine
                        TapHandler { onTapped: page.listingChanges = !page.listingChanges }
                    }
                    ActionButton {
                        objectName: "planChangesButton"
                        kind: "ghost"
                        visible: page.plan.changes.length > 0
                        text: page.listingChanges ? "Hide changes" : "Show changes"
                        onClicked: page.listingChanges = !page.listingChanges
                    }
                    ActionButton { objectName: "planSeen"; text: "Mark as seen"; enabled: page.plan.changes.length > 0; onClicked: page.plan.markSeen() }
                }
                Repeater {
                    model: page.listingChanges ? page.plan.changes : []
                    T.ItemDelegate {
                        id: change
                        required property var modelData
                        objectName: "planChange"
                        Layout.fillWidth: true
                        enabled: modelData.leads
                        onClicked: page.show(modelData.goal, modelData.step)
                        implicitHeight: Look.control
                        leftPadding: Look.s; rightPadding: Look.s
                        hoverEnabled: true
                        Accessible.name: modelData.title + ", " + modelData.text
                        background: Rectangle { radius: Look.radius; color: change.hovered ? Look.hover : "transparent"; border.width: change.visualFocus ? 2 : 0; border.color: Look.focus }
                        contentItem: RowLayout {
                            spacing: Look.m
                            Words { Layout.fillWidth: true; text: change.modelData.title + (change.modelData.goalTitle ? " \u2014 " + change.modelData.goalTitle : "") }
                            Muted { text: change.modelData.text }
                        }
                    }
                }
                Words {
                    objectName: "planProblem"
                    Layout.fillWidth: true
                    visible: text !== ""
                    wrapMode: Text.Wrap
                    color: Look.toneInk("bad")
                    text: page.plan.problem
                }
                Repeater {
                    model: page.plan.notes
                    Muted { required property string modelData; Layout.fillWidth: true; text: modelData }
                }
                Loader { Layout.fillWidth: true; active: !page.wide; visible: active; sourceComponent: Waits {} }
                Muted { visible: page.plan.loaded && list.count === 0; text: "Nothing is ordered." }
                Muted { visible: !page.plan.loaded && page.plan.problem === ""; text: "Reading…" }
            }
        }

        Flickable {
            id: side
            visible: page.wide
            Layout.preferredWidth: Look.size(300) + Look.xl
            Layout.fillHeight: true
            clip: true
            topMargin: Look.xl
            bottomMargin: Look.xl
            contentHeight: aside.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
            ColumnLayout {
                id: aside
                width: side.width - Look.xl
                spacing: Look.xl
                Loader { Layout.fillWidth: true; active: page.wide; sourceComponent: Waits {} }
                Sources { Layout.fillWidth: true }
            }
        }
            Item { Layout.fillWidth: true; Layout.preferredWidth: 0 }
        }
        }
        }
        }
    }

    SyDialog {
        id: chooser
        objectName: "planChooser"
        property var done: null
        property var entries: []
        function offer(title, items, then) { chooser.title = title; entries = items; done = then; open() }
        preferredWidth: Kirigami.Units.gridUnit * 22
        // The list is filled as it opens: the height follows it.
        preferredHeight: choices.implicitHeight + topPadding + bottomPadding + (header ? header.height : 0)
        ColumnLayout {
            id: choices
            spacing: 0
            Repeater {
                model: chooser.entries
                QQC2.ItemDelegate {
                    id: entry
                    required property var modelData
                    objectName: "planChoice"
                    Layout.fillWidth: true
                    onClicked: { const then = chooser.done; chooser.close(); then(entry.modelData.id) }
                    contentItem: QQC2.Label { textFormat: Text.PlainText; elide: Text.ElideRight; text: entry.modelData.title }
                }
            }
        }
    }

    SyDialog {
        id: naming
        objectName: "planNaming"
        property var done: null
        preferredWidth: Kirigami.Units.gridUnit * 24
        standardButtons: Kirigami.Dialog.Ok | Kirigami.Dialog.Cancel
        function ask(title, was, then) { naming.title = title; name.text = was; done = then; open(); name.forceActiveFocus() }
        onAccepted: if (name.text.trim() !== "") done(name.text.trim())
        EntryField { id: name; objectName: "planName"; Accessible.name: naming.title; onAccepted: naming.accept() }
    }
}
