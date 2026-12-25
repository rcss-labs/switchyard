import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// One agent's plan: what waits for the owner, what it does now, what comes next, and what is done, folded.
Item {
    id: view
    /// The Plan page: its menus and dialogs.
    property var screen
    readonly property var head: app.plan.agentHead
    property string shownAgent: ""

    Connections {
        target: app.plan
        // Another agent is read from its beginning.
        function onChanged() {
            if (view.shownAgent === app.plan.chosen) return
            view.shownAgent = app.plan.chosen
            list.currentIndex = -1
            Qt.callLater(list.positionViewAtBeginning)
        }
    }

    function pick(index) { list.currentIndex = index; list.forceActiveFocus() }
    function menuFor(row) { screen.menuFor(row) }
    function act(wait) {
        if (wait.what === "question") app.plan.answer(wait.session)
        else if (wait.what === "pull") app.plan.openPull(wait.session, wait.url)
        else app.plan.open(wait.goal, wait.step)
    }
    function stepMenu(wait) { screen.menuFor({ kind: "step", goal: wait.goal, step: wait.step, title: wait.title }) }

    /// A menu shows only under the pointer or with the keyboard on it: the page stays calm.
    component More: ActionButton {
        property bool near: false
        opacity: near || activeFocus ? 1 : 0
        objectName: "planMore"
        kind: "ghost"; tip: "More"; icon.name: "overflow-menu"
        implicitHeight: Look.size(28); implicitWidth: implicitHeight
    }

    ListView {
        id: list
        objectName: "planAgentList"
        Accessible.role: Accessible.List
        Accessible.name: "Plan of " + (view.head.name || "")
        anchors { top: parent.top; bottom: foot.top; horizontalCenter: parent.horizontalCenter }
        width: Math.min(parent.width - Look.xl * 2, 760) + Look.m
        clip: true
        model: app.plan.agentPage
        reuseItems: false
        currentIndex: -1
        keyNavigationEnabled: false
        activeFocusOnTab: true
        bottomMargin: Look.xl
        boundsBehavior: Flickable.StopAtBounds
        QQC2.ScrollBar.vertical: ThinBar {}
        /// A heading that does nothing is no stop.
        function stops(i) { const r = app.plan.agentPage.at(i); return r.kind !== "empty" && !(r.kind === "section" && r.fold === "") }
        function move(by) {
            for (let i = currentIndex + by; i >= 0 && i < count; i += by)
                if (stops(i)) { currentIndex = i; positionViewAtIndex(i, ListView.Contain); return }
        }
        function press(toggleOnly) {
            const row = app.plan.agentPage.at(currentIndex)
            if (row.kind === "section" || row.kind === "more") app.plan.unfoldAgent(row.fold)
            else if (row.kind === "step" && !toggleOnly) app.plan.open(row.goal, row.step)
            else if (row.kind === "wait" && !toggleOnly && row.action !== "") view.act(row)
        }
        onActiveFocusChanged: if (activeFocus && currentIndex < 0) move(1)
        Keys.onUpPressed: move(-1)
        Keys.onDownPressed: move(1)
        Keys.onReturnPressed: press(false)
        Keys.onEnterPressed: press(false)
        Keys.onSpacePressed: press(true)
        Keys.onMenuPressed: {
            const row = app.plan.agentPage.at(currentIndex)
            if (row.kind === "step" || row.kind === "goalname") view.menuFor(row)
            else if (row.kind === "wait" && row.what === "step") view.stepMenu(row)
        }

        header: ColumnLayout {
            width: list.width - Look.m
            spacing: Look.xs
            // A list keeps its place when its header grows: whoever stands at the top keeps seeing the top.
            property real before: 0
            onHeightChanged: {
                if (Math.abs(list.contentY + before + list.topMargin) < 2) Qt.callLater(list.positionViewAtBeginning)
                before = height
            }
            Item { implicitHeight: Look.l }
            Words {
                objectName: "planAgentName"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
                font.pixelSize: Look.size(18)
                font.weight: Font.DemiBold
                text: view.head.name || ""
            }
            Words { Layout.fillWidth: true; quiet: true; text: view.head.line || "" }
            Words {
                Layout.fillWidth: true
                visible: text !== ""
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                color: Look.toneInk("bad")
                text: view.head.failure || ""
            }
            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: Look.s
                spacing: Look.s
                ActionButton {
                    objectName: "planAgentOpen"
                    visible: view.head.open === true
                    text: "Open agent"
                    onClicked: app.plan.openAgent(view.head.id)
                }
                ActionButton {
                    objectName: "planAgentAsk"
                    visible: view.head.askable === true
                    kind: "ghost"
                    text: "Ask for its plan"
                    onClicked: app.plan.ask(view.head.id)
                }
                Words {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 0
                    quiet: true
                    wrapMode: Text.Wrap
                    text: app.plan.asking >= 0 && view.head.id ? app.plan.askState(view.head.id) : ""
                }
            }
            Words {
                objectName: "planProblem"
                Layout.fillWidth: true
                visible: text !== ""
                wrapMode: Text.Wrap
                color: Look.toneInk("bad")
                text: app.plan.problem
            }
            // The one goal; several stand as headings among their steps.
            RowLayout {
                HoverHandler { id: titleHover }
                visible: view.head.goal !== undefined
                Layout.fillWidth: true
                Layout.topMargin: Look.m
                Words { Layout.fillWidth: true; text: view.head.goal ? view.head.goal.title : ""; font.weight: Font.DemiBold }
                More {
                    near: titleHover.hovered
                    Accessible.name: "More for the goal " + (view.head.goal ? view.head.goal.title : "")
                    onClicked: view.menuFor(view.head.goal)
                }
            }
        }

        delegate: Item {
            id: line
            required property var row
            required property string key
            required property int index
            readonly property bool current: ListView.isCurrentItem && list.activeFocus
            width: list.width - Look.m
            implicitHeight: body.item ? body.item.implicitHeight : 0
            Loader {
                id: body
                width: parent.width
                sourceComponent: line.row.kind === "step" ? step : line.row.kind === "wait" ? wait
                    : line.row.kind === "section" ? section : line.row.kind === "goalname" ? goalName
                    : line.row.kind === "more" ? more : empty
            }
            Component {
                id: step
                PlanGoal { row: line.row; key: line.key; index: line.index; screen: view; current: line.current }
            }
            Component {
                id: wait
                Item {
                    objectName: "planAgentWait_" + line.row.what
                    implicitHeight: card.height + Look.s
                    Rectangle {
                        id: card
                        width: parent.width
                        height: inside.implicitHeight + Look.l * 2
                        radius: Look.cardRadius
                        color: Look.card
                        border.width: line.current ? 2 : 1
                        border.color: line.current ? Look.focus : Qt.alpha(Brand.signalOrange, 0.7)
                        HoverHandler { id: cardHover }
                        RowLayout {
                            id: inside
                            anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Look.l }
                            spacing: Look.m
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Look.xs
                                Words { Layout.fillWidth: true; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; font.weight: Font.DemiBold; text: line.row.title || "" }
                                Repeater {
                                    model: [line.row.text, line.row.note].filter(t => !!t)
                                    Words { required property string modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; maximumLineCount: 3; elide: Text.ElideRight; text: modelData }
                                }
                                Words { Layout.fillWidth: true; small: true; quiet: true; text: [line.row.since, line.row.why].filter(t => !!t).join(" \u00b7 ") }
                            }
                            ActionButton {
                                objectName: "planWaitDo"
                                visible: !!line.row.action
                                text: line.row.action || ""
                                Accessible.name: (line.row.action || "") + ": " + (line.row.title || "")
                                onClicked: view.act(line.row)
                            }
                            More {
                                near: cardHover.hovered || line.current
                                visible: line.row.what === "step"
                                Accessible.name: "Set the state of " + (line.row.title || "")
                                onClicked: view.stepMenu(line.row)
                            }
                        }
                    }
                }
            }
            Component {
                id: section
                T.AbstractButton {
                    id: heading
                    objectName: "planSection_" + line.key.slice(line.key.lastIndexOf("/") + 1)
                    readonly property bool folds: line.row.fold !== ""
                    enabled: folds
                    hoverEnabled: true
                    focusPolicy: Qt.NoFocus
                    implicitHeight: Look.size(folds ? 44 : 40)
                    Accessible.name: line.row.title + (line.row.count ? " " + line.row.count : "") + (folds ? ", " + (line.row.open ? "open" : "closed") : "")
                    onClicked: app.plan.unfoldAgent(line.row.fold)
                    background: Item {
                        Rectangle {
                            visible: heading.folds && (heading.hovered || line.current)
                            anchors { fill: parent; topMargin: Look.m; bottomMargin: 4 }
                            radius: Look.radius
                            color: heading.hovered ? Look.hover : "transparent"
                            border.width: line.current ? 2 : 0
                            border.color: Look.focus
                        }
                    }
                    contentItem: Item {
                        Row {
                            anchors { left: parent.left; bottom: parent.bottom; bottomMargin: heading.folds ? Look.m : Look.s }
                            spacing: Look.s
                            Glyph { visible: heading.folds; source: line.row.open ? "arrow-down" : "arrow-right"; size: 14; anchors.verticalCenter: parent.verticalCenter }
                            Words {
                                text: (line.row.title || "").toUpperCase() + (line.row.count ? "  " + line.row.count : "")
                                    + (line.row.skipped ? "  \u00b7  " + line.row.skipped + " SKIPPED" : "")
                                small: true
                                font.weight: Font.DemiBold
                                font.letterSpacing: 0.6
                                color: line.row.title === "Waits for you" ? Look.toneInk("attention") : line.row.title === "Failed" ? Look.toneInk("bad") : Look.quiet
                            }
                        }
                    }
                }
            }
            Component {
                id: goalName
                RowLayout {
                    implicitHeight: Look.size(32)
                    HoverHandler { id: goalHover }
                    Words { Layout.fillWidth: true; Layout.leftMargin: 2; text: line.row.title || ""; quiet: true }
                    More {
                        near: goalHover.hovered || line.current
                        Accessible.name: "More for the goal " + (line.row.title || "")
                        onClicked: view.menuFor(line.row)
                    }
                }
            }
            Component {
                id: more
                Item {
                    implicitHeight: Look.control
                    ActionButton { kind: "ghost"; text: line.row.title || ""; checked: line.current; onClicked: app.plan.unfoldAgent(line.row.fold) }
                }
            }
            Component {
                id: empty
                Item {
                    implicitHeight: Look.size(60)
                    Words { anchors.verticalCenter: parent.verticalCenter; quiet: true; text: line.row.title || "" }
                }
            }
        }
    }

    // What changed is told for all agents, and quietly here.
    Item {
        id: foot
        anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
        visible: app.plan.changes.length > 0
        height: visible ? Look.size(48) : 0
        Rectangle { width: parent.width; height: 1; color: Look.line }
        RowLayout {
            anchors { fill: parent; leftMargin: Look.xl; rightMargin: Look.xl }
            spacing: Look.s
            Words { objectName: "planAgentSince"; Layout.fillWidth: true; Layout.preferredWidth: 0; small: true; quiet: true; text: app.plan.sinceLine }
            ActionButton {
                objectName: "planAgentChanges"
                kind: "ghost"
                text: "Show changes"
                onClicked: { view.screen.listingChanges = true; app.plan.showAll() }
            }
            ActionButton { objectName: "planAgentSeen"; kind: "ghost"; text: "Mark all as seen"; onClicked: app.plan.markSeen() }
        }
    }
}
