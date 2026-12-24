import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Plan: everything that is ordered, what is done, what runs, what waits and for whom (docs/api.md, "Plan").
Kirigami.Page {
    id: page
    objectName: "planPage"
    padding: 0
    readonly property var plan: app.plan
    readonly property bool wide: width >= Kirigami.Units.gridUnit * 56
    property bool listingChanges: false
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    Accessible.name: "Plan"

    onVisibleChanged: if (visible) list.forceActiveFocus()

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

    header: QQC2.ToolBar {
        position: QQC2.ToolBar.Header
        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading { level: 3; text: "Everything that is ordered"; elide: Text.ElideRight; Layout.fillWidth: true; Layout.leftMargin: Kirigami.Units.smallSpacing }
            QQC2.Label { objectName: "planSummary"; visible: page.wide; textFormat: Text.PlainText; text: page.plan.summary; opacity: 0.7 }
            QQC2.CheckBox { objectName: "planShowFinished"; text: "Show finished"; checked: page.plan.showFinished; onToggled: page.plan.showFinished = checked }
            QQC2.CheckBox { objectName: "planShowHidden"; text: "Show hidden"; checked: page.plan.showHidden; onToggled: page.plan.showHidden = checked }
            QQC2.Button {
                objectName: "planNewGroup"
                text: "New group…"
                onClicked: page.askName("New group", "", (t) => page.plan.edit({ op: "add_group", title: t }))
            }
        }
    }

    component Muted: QQC2.Label { textFormat: Text.PlainText; opacity: 0.7; wrapMode: Text.Wrap }

    component Waits: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing
        visible: page.plan.waits.length > 0
        RowLayout {
            Kirigami.Heading { level: 4; text: "Waits for you" }
            Badge { text: page.plan.waits.length }
        }
        Repeater {
            model: page.plan.waits
            Rectangle {
                id: wait
                required property var modelData
                objectName: "planWait_" + modelData.kind
                Layout.fillWidth: true
                implicitHeight: waitBody.implicitHeight + Kirigami.Units.largeSpacing
                radius: Kirigami.Units.cornerRadius * 2
                color: Kirigami.Theme.alternateBackgroundColor
                border.color: Qt.alpha(Brand.signalOrange, 0.6)
                TapHandler { enabled: wait.modelData.action === "Show"; onTapped: page.show(wait.modelData.goal, wait.modelData.step) }
                ColumnLayout {
                    id: waitBody
                    anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.largeSpacing }
                    spacing: 0
                    QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; font.bold: true; text: wait.modelData.title }
                    QQC2.Label { Layout.fillWidth: true; visible: text !== ""; textFormat: Text.PlainText; wrapMode: Text.Wrap; maximumLineCount: 3; elide: Text.ElideRight; text: wait.modelData.text }
                    RowLayout {
                        Muted {
                            Layout.fillWidth: true
                            Layout.preferredWidth: 0
                            elide: Text.ElideRight
                            wrapMode: Text.NoWrap
                            text: wait.modelData.agent
                        }
                        Muted { text: wait.modelData.since; wrapMode: Text.NoWrap }
                        QQC2.Button {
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
        Kirigami.Heading { level: 5; text: "Where a step comes from" }
        Repeater {
            model: page.plan.sources
            Muted { required property var modelData; text: modelData.source + " \u00b7 " + modelData.count }
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        ListView {
            id: list
            objectName: "planList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: page.plan.rows
            reuseItems: false
            currentIndex: -1
            keyNavigationEnabled: true
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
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
                width: list.width - Kirigami.Units.gridUnit
                screen: page
                current: ListView.isCurrentItem && list.activeFocus
            }

            header: ColumnLayout {
                width: list.width - Kirigami.Units.gridUnit
                spacing: Kirigami.Units.largeSpacing
                // A list keeps its place when its header grows: whoever stands at the top keeps seeing the top.
                property real before: 0
                onHeightChanged: {
                    if (Math.abs(list.contentY + before) < 2) Qt.callLater(list.positionViewAtBeginning)
                    before = height
                }
                RowLayout {
                    Layout.fillWidth: true
                    visible: page.plan.loaded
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
                            padding: Kirigami.Units.smallSpacing
                            background: Rectangle {
                                radius: Kirigami.Units.cornerRadius * 2
                                color: Kirigami.Theme.alternateBackgroundColor
                                border.color: tile.visualFocus || tile.hovered ? Kirigami.Theme.highlightColor : "transparent"
                            }
                            contentItem: ColumnLayout {
                                spacing: 0
                                QQC2.Label { Layout.alignment: Qt.AlignHCenter; text: tile.number; font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.6; font.bold: true }
                                QQC2.Label { Layout.alignment: Qt.AlignHCenter; text: tile.modelData[1]; opacity: 0.7 }
                            }
                        }
                    }
                }
                Muted { objectName: "planStale"; visible: text !== ""; text: page.plan.staleLine }
                Muted { visible: text !== ""; text: (page.plan.counts.skipped || 0) > 0 ? page.plan.counts.skipped + " skipped" : "" }
                RowLayout {
                    Layout.fillWidth: true
                    visible: page.plan.sinceLine !== ""
                    QQC2.Label {
                        objectName: "planSince"
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        text: page.plan.sinceLine
                        TapHandler { onTapped: page.listingChanges = !page.listingChanges }
                    }
                    QQC2.Button {
                        objectName: "planChangesButton"
                        flat: true
                        visible: page.plan.changes.length > 0
                        text: page.listingChanges ? "Hide changes" : "Show changes"
                        onClicked: page.listingChanges = !page.listingChanges
                    }
                    QQC2.Button { objectName: "planSeen"; text: "Mark as seen"; enabled: page.plan.changes.length > 0; onClicked: page.plan.markSeen() }
                }
                Repeater {
                    model: page.listingChanges ? page.plan.changes : []
                    QQC2.ItemDelegate {
                        id: change
                        required property var modelData
                        objectName: "planChange"
                        Layout.fillWidth: true
                        enabled: modelData.leads
                        onClicked: page.show(modelData.goal, modelData.step)
                        contentItem: RowLayout {
                            QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; elide: Text.ElideRight; text: change.modelData.title + (change.modelData.goalTitle ? " \u2014 " + change.modelData.goalTitle : "") }
                            Muted { text: change.modelData.text }
                        }
                    }
                }
                QQC2.Label {
                    objectName: "planProblem"
                    Layout.fillWidth: true
                    visible: text !== ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: Brand.tone(Kirigami.Theme.backgroundColor.hslLightness < 0.5, "bad", Kirigami.Theme.textColor)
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

        QQC2.ScrollView {
            id: side
            visible: page.wide
            Layout.preferredWidth: Kirigami.Units.gridUnit * 17
            Layout.fillHeight: true
            contentWidth: availableWidth
            ColumnLayout {
                width: side.availableWidth
                spacing: Kirigami.Units.largeSpacing * 2
                Loader { Layout.fillWidth: true; active: page.wide; sourceComponent: Waits {} }
                Sources { Layout.fillWidth: true }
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
        QQC2.TextField { id: name; objectName: "planName"; onAccepted: naming.accept() }
    }
}
