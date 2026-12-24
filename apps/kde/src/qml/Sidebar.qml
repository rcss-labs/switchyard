import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Rectangle {
    id: sidebar
    property string section: "inbox"
    /// A low window: the fixed rows take less, so that agents stay in sight. A new row takes `rowPadding` too.
    readonly property bool low: height < Kirigami.Units.gridUnit * 42
    readonly property real rowPadding: low ? 1 : Kirigami.Units.smallSpacing
    readonly property int rowIcon: low ? Kirigami.Units.iconSizes.small : Kirigami.Units.iconSizes.smallMedium
    signal inboxRequested()
    signal questionsRequested()
    signal branchesRequested()
    signal skillsRequested()
    signal usageRequested()
    signal machineRequested()
    signal leftRunningRequested()
    signal searchRequested()
    signal planRequested()
    signal timelineRequested()
    signal logsRequested()
    signal teachRequested(string project)
    signal agentRequested(string id)
    signal settingsRequested(string name)
    signal newAgentRequested()
    function focusSearch() { search.forceActiveFocus() }

    color: Kirigami.Theme.alternateBackgroundColor
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false

    // Asked once; the dialog says the files stay. Delete on a finished agent and the menus below both come here.
    function askRemove(ids) { if (ids.length > 0) removeDialog.ask(ids) }
    RemoveDialog { id: removeDialog }

    readonly property var groupOrder: ["Waiting on me", "Running", "Review", "Done"]

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.smallSpacing
        spacing: sidebar.low ? 0 : Kirigami.Units.smallSpacing

        PrimaryButton {
            Layout.fillWidth: true
            text: "New agent"
            icon.name: "list-add"
            onClicked: sidebar.newAgentRequested()
            Accessible.description: "Start an agent with no ticket behind it (Ctrl+N)"
        }
        Kirigami.SearchField {
            id: search
            Layout.fillWidth: true
            placeholderText: "Search agents"
            Component.onCompleted: text = app.agentSearch
            onTextChanged: app.setAgentSearch(text)
        }

        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            objectName: "questionsRow"
            visible: app.questions.count > 0 || highlighted
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "questions" && app.selectedAgentId === ""
            onClicked: sidebar.questionsRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "help-contextual"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Questions"; Layout.fillWidth: true; font.bold: app.questions.count > 0 }
                Badge { objectName: "questionsCount"; visible: app.questions.count > 0; text: app.questions.count }
            }
        }
        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            id: inboxRow
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "inbox" && app.selectedAgentId === ""
            onClicked: sidebar.inboxRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "mail-folder-inbox"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Inbox"; Layout.fillWidth: true; font.bold: app.inboxUnseen > 0 }
                Badge { visible: app.inboxUnseen > 0; text: app.inboxUnseen }
            }
        }

        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            objectName: "branchesRow"
            visible: app.branches.supported
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "branches" && app.selectedAgentId === ""
            onClicked: sidebar.branchesRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "vcs-branch"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Branches"; Layout.fillWidth: true; elide: Text.ElideRight }
            }
        }

        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            objectName: "searchRow"
            visible: app.search.supported
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "search" && app.selectedAgentId === ""
            onClicked: sidebar.searchRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "search"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Search old work"; Layout.fillWidth: true; elide: Text.ElideRight }
            }
        }
        QQC2.ItemDelegate {
            id: planRow
            objectName: "planRow"
            visible: app.plan.supported
            /// What waits for the owner, as the plan says it.
            readonly property int waits: app.plan.waitCount
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "plan" && app.selectedAgentId === ""
            onClicked: sidebar.planRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "view-task"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Plan"; Layout.fillWidth: true }
                Badge { objectName: "planWaits"; visible: planRow.waits > 0; text: planRow.waits }
            }
        }
        QQC2.ItemDelegate {
            objectName: "timelineRow"
            visible: app.timeline.supported
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "timeline" && app.selectedAgentId === ""
            onClicked: sidebar.timelineRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "view-calendar-timeline"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Timeline"; Layout.fillWidth: true }
            }
        }
        QQC2.ItemDelegate {
            objectName: "logsRow"
            visible: app.logReader.supported
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "logs" && app.selectedAgentId === ""
            onClicked: sidebar.logsRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "text-x-log"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                QQC2.Label { text: "Logs"; Layout.fillWidth: true }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            Kirigami.Heading {
                level: 5
                text: "AI agents"
                opacity: 0.7
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.smallSpacing
            }
            QQC2.ToolButton {
                id: groupButton
                objectName: "groupByButton"
                icon.name: "view-group"
                text: ({ state: "State", project: "Project", computer: "Computer" })[app.groupBy]
                Accessible.name: "Group agents by: " + text
                onClicked: groupByMenu.popup(groupButton, 0, height)
                QQC2.Menu {
                    id: groupByMenu
                    QQC2.MenuItem { enabled: false; text: "Group agents by" }
                    Repeater {
                        model: [["state", "State"], ["project", "Project"], ["computer", "Computer"]]
                        delegate: QQC2.MenuItem {
                            required property var modelData
                            objectName: "groupBy_" + modelData[0]
                            text: modelData[1]
                            checkable: true
                            checked: app.groupBy === modelData[0]
                            onTriggered: app.groupBy = modelData[0]
                        }
                    }
                }
            }
        }

        ListView {
            id: list
            objectName: "agentList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: app.agents
            currentIndex: -1
            reuseItems: false
            section.property: "group"
            section.delegate: RowLayout {
                id: header
                // Not a required property: a reused header would keep the section it was made for.
                readonly property var info: app.agents.revision >= 0 ? app.agents.group(section) : ({})
                readonly property bool local: info.kind === "project" && app.teach.revision >= 0 && app.isLocalProject(info.path)
                readonly property int toSay: local ? app.teach.count(info.path) : 0
                width: ListView.view ? ListView.view.width : 0
                height: Kirigami.Units.gridUnit * 1.6
                spacing: Kirigami.Units.smallSpacing
                // The Done group: right click offers to remove every finished agent shown. A project: its colour.
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    enabled: (section === "Done" && app.removeSupported) || (header.info.kind === "project" && (app.projectsSupported || app.teach.supported))
                    onTapped: {
                        if (header.info.kind !== "project") groupMenu.popup()
                        else if (app.teach.supported && header.local) { projectMenu.path = header.info.path; projectMenu.popup() }
                        else if (app.projectsSupported) { colourMenu.path = header.info.path; colourMenu.popup() }
                    }
                }
                Rectangle {
                    visible: header.info.color !== ""
                    Layout.leftMargin: Kirigami.Units.smallSpacing
                    implicitWidth: Kirigami.Units.gridUnit * 0.6
                    implicitHeight: implicitWidth
                    radius: 2
                    color: Brand.projectColor(header.info.color)
                }
                QQC2.Label {
                    objectName: "group_" + header.info.title
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    Layout.leftMargin: header.info.color !== "" ? 0 : Kirigami.Units.smallSpacing
                    elide: Text.ElideMiddle
                    text: header.info.title + " (" + header.info.count + ")"
                    font: { const f = Kirigami.Theme.smallFont; f.bold = true; return f }
                    readonly property bool dark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
                    color: section === "Waiting on me" ? (app.waitingCount === 0 ? Brand.tealInk(dark) : dark ? Brand.signalOrange : Brand.orangeText)
                         : section === "Failed" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
                }
                // What the owner keeps saying to this project's agents.
                QQC2.ToolButton {
                    objectName: "teachCount_" + header.info.title
                    visible: header.toSay > 0
                    Layout.rightMargin: Kirigami.Units.smallSpacing
                    implicitHeight: header.height
                    icon.name: "documentinfo"
                    text: header.toSay
                    font: Kirigami.Theme.smallFont
                    Accessible.name: "What agents should know: " + header.toSay
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.text: "What agents should know"
                    onClicked: sidebar.teachRequested(header.info.path)
                }
            }
            ColourMenu { id: colourMenu; title: "Colour" }
            QQC2.Menu {
                id: projectMenu
                property string path: ""
                QQC2.MenuItem {
                    objectName: "projectTeach"
                    text: "What agents should know"
                    onTriggered: sidebar.teachRequested(projectMenu.path)
                }
                ColourMenu { title: "Colour"; path: projectMenu.path; enabled: app.projectsSupported }
            }
            QQC2.Menu {
                id: groupMenu
                QQC2.MenuItem {
                    objectName: "removeAllFinished"
                    text: "Remove all finished"
                    icon.name: "list-remove"
                    enabled: app.finishedAgentIds().length > 0
                    onTriggered: sidebar.askRemove(app.finishedAgentIds())
                }
            }
            delegate: QQC2.ItemDelegate {
                id: row
                font: Kirigami.Theme.defaultFont
                required property string agentId
                required property string name
                required property string agent
                required property string host
                required property string branch
                required property string state
                required property string stateLabel
                required property string waitingWords
                required property bool finishedTurn
                required property bool pinned
                required property string projectColor
                required property string repoPath
                required property string progressLine
                required property int progressDone
                required property int progressTotal
                required property double workingSince
                required property bool circling
                required property var account
                required property int running
                required property var filesSeen
                // The whole account line and the counts of files, on hover.
                readonly property string facts: [
                    (app.account.supported && app.account.revision >= 0 && account.computer !== undefined
                        ? app.account.marks(account, app.settings.account_marks || []).map(m => (m.name ? m.name + ": " : "") + m.text).join("\n") : ""),
                    app.files.supported && filesSeen.read !== undefined ? filesSeen.read + " files read, " + filesSeen.changed + " changed" : ""
                ].filter(t => t !== "").join("\n")
                /// A tooltip guesses markup, and these words are from outside.
                readonly property string tip: app.plainText(facts)
                QQC2.ToolTip.visible: hovered && facts !== ""
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                QQC2.ToolTip.text: tip
                readonly property bool reports: app.progress.supported && (state === "running" || (state === "waiting_on_me" && !finishedTurn))
                objectName: "row_" + agentId
                width: ListView.view.width
                highlighted: app.selectedAgentId === agentId
                onClicked: { forceActiveFocus(); sidebar.agentRequested(agentId) }
                Accessible.name: name + ", " + stateLabel
                Keys.onDeletePressed: if (app.canRemove(agentId)) sidebar.askRemove([agentId])
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    enabled: app.projectsSupported || app.templates.supported || app.teach.supported || app.canRemove(row.agentId) || (app.circles.revision >= 0 && app.circles.quiet(row.agentId))
                    onTapped: rowMenu.popup()
                }
                QQC2.Menu {
                    id: rowMenu
                    QQC2.MenuItem {
                        objectName: "pinAgent"
                        visible: app.projectsSupported
                        height: visible ? implicitHeight : 0
                        text: row.pinned ? "Unpin" : "Pin"
                        icon.name: row.pinned ? "window-unpin" : "window-pin"
                        onTriggered: app.setPinned(row.agentId, !row.pinned)
                    }
                    ColourMenu { title: "Project colour"; path: row.repoPath; enabled: app.projectsSupported }
                    QQC2.MenuItem {
                        objectName: "rowWatchCircles"
                        visible: app.circles.revision >= 0 && app.circles.quiet(row.agentId)
                        height: visible ? implicitHeight : 0
                        text: "Watch for circles again"
                        onTriggered: app.circles.setQuiet(row.agentId, false)
                    }
                    QQC2.MenuItem {
                        objectName: "rowTeach"
                        visible: app.teach.supported && row.repoPath !== "" && (row.host === "" || row.host === "local")
                        height: visible ? implicitHeight : 0
                        text: "What agents should know"
                        onTriggered: sidebar.teachRequested(row.repoPath)
                    }
                    QQC2.MenuItem {
                        objectName: "saveAgentAsTemplate"
                        visible: app.templates.supported
                        height: visible ? implicitHeight : 0
                        text: "Save as template\u2026"
                        icon.name: "document-save-as"
                        onTriggered: app.templates.fromSession(row.agentId)
                    }
                    QQC2.MenuItem {
                        objectName: "removeFromList"
                        visible: app.canRemove(row.agentId)
                        height: visible ? implicitHeight : 0
                        text: "Remove from list"
                        icon.name: "list-remove"
                        onTriggered: sidebar.askRemove([row.agentId])
                    }
                }
                Rectangle {
                    objectName: "projectBar_" + row.agentId
                    visible: row.projectColor !== ""
                    anchors { left: parent.left; top: parent.top; bottom: parent.bottom; topMargin: 2; bottomMargin: 2 }
                    width: 3
                    radius: 1.5
                    color: Brand.projectColor(row.projectColor)
                }
                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing
                    Rectangle {
                        objectName: "dot_" + row.agentId
                        implicitWidth: Kirigami.Units.gridUnit * 0.6
                        implicitHeight: implicitWidth
                        radius: width / 2
                        color: row.state === "waiting_on_me" ? Brand.askMark(row.finishedTurn)
                             : row.state === "failed" ? Kirigami.Theme.negativeTextColor
                             : row.state === "running" || row.state === "preparing" ? Kirigami.Theme.positiveTextColor
                             : row.state === "review" ? Brand.infoBlue : Kirigami.Theme.disabledTextColor
                    }
                    ColumnLayout {
                        spacing: 0
                        Layout.fillWidth: true
                        RowLayout {
                            Layout.fillWidth: true
                            QQC2.Label { textFormat: Text.PlainText; text: row.name; elide: Text.ElideRight; Layout.fillWidth: true; font.bold: row.state === "waiting_on_me" }
                            QQC2.Label {
                                objectName: "progressTime_" + row.agentId
                                visible: row.reports && row.state === "running" && text !== ""
                                textFormat: Text.PlainText
                                text: app.progress.elapsed(row.workingSince, app.progress.now)
                                font: Kirigami.Theme.smallFont
                                opacity: 0.6
                            }
                        }
                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            opacity: 0.7
                            font: Kirigami.Theme.smallFont
                            text: (row.agent === "codex" ? "Codex" : "Claude")
                                + (row.host !== "local" ? " @ " + row.host : "")
                                + (row.state === "failed" ? " - Failed" : row.state === "preparing" ? " - Preparing" : "")
                                + (row.waitingWords ? " - " + row.waitingWords : "")
                        }
                        QQC2.Label {
                            objectName: "runningCount_" + row.agentId
                            visible: app.running.supported && row.running > 0
                            textFormat: Text.PlainText
                            text: row.running === 1 ? "1 server" : row.running + " servers"
                            font: Kirigami.Theme.smallFont
                            opacity: 0.7
                            // Its own click: it leads to Left running, not to the agent.
                            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: sidebar.leftRunningRequested() }
                        }
                        AccountMarks { Layout.fillWidth: true; account: row.account; namedOnly: true; prefix: "rowMark_" + row.agentId + "_" }
                        // One that waits shows its question in the line above instead.
                        QQC2.Label {
                            objectName: "progressLine_" + row.agentId
                            visible: row.reports && row.state === "running" && row.progressLine !== ""
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            text: row.progressLine
                            font: Kirigami.Theme.smallFont
                        }
                        QQC2.Label {
                            objectName: "circlingChip_" + row.agentId
                            visible: app.circles.supported && row.circling
                            textFormat: Text.PlainText
                            text: "Seems to go in circles"
                            color: Kirigami.Theme.textColor
                            font: Kirigami.Theme.smallFont
                            leftPadding: Kirigami.Units.smallSpacing
                            rightPadding: Kirigami.Units.smallSpacing
                            background: Rectangle { radius: 4; color: Qt.rgba(0.95, 0.75, 0.05, 0.28) }
                        }
                        QQC2.Label {
                            objectName: "limitStop_" + row.agentId
                            Layout.fillWidth: true
                            visible: text !== ""
                            wrapMode: Text.Wrap
                            textFormat: Text.PlainText
                            text: app.limits.revision >= 0 ? app.limits.stopLine(row.agentId, app.limits.now) : ""
                            font: Kirigami.Theme.smallFont
                        }
                        ProgressBar {
                            objectName: "progressBar_" + row.agentId
                            countName: "progressCount_" + row.agentId
                            visible: row.reports && row.progressTotal > 0
                            Layout.fillWidth: true
                            done: row.progressDone
                            total: row.progressTotal
                        }
                    }
                }
            }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.largeSpacing * 2
                visible: list.count === 0
                text: app.plainText(app.agentCount === 0 ? "No agents yet" : "No matching agents")
                explanation: app.plainText(app.agentCount === 0 ? "Choose New agent, or send an inbox item to an agent." : "Nothing matches the search.")
            }
        }

        // Two agents, one file: up to three here, all in the panel.
        ColumnLayout {
            id: fileNotices
            readonly property var loud: app.collisions.revision >= 0 ? app.collisions.cards.filter(card => !card.muted) : []
            Layout.fillWidth: true
            spacing: 0
            visible: app.collisions.supported && app.collisions.cards.length > 0
            Repeater {
                model: Math.min(3, fileNotices.loud.length)
                QQC2.ItemDelegate {
                    id: fileNotice
                    required property int index
                    readonly property var card: fileNotices.loud[index] || ({})
                    objectName: "collisionNotice_" + index
                    Layout.fillWidth: true
                    onClicked: app.collisions.panelOpen = true
                    contentItem: ColumnLayout {
                        spacing: 0
                        QQC2.Label { textFormat: Text.PlainText; text: "Two agents, one file"; font.bold: true }
                        QQC2.Label { Layout.fillWidth: true; elide: Text.ElideMiddle; textFormat: Text.PlainText; text: fileNotice.card.path || ""; font: Kirigami.Theme.smallFont }
                    }
                }
            }
            QQC2.ItemDelegate {
                objectName: "collisionAll"
                Layout.fillWidth: true
                visible: fileNotices.loud.length > 3 || fileNotices.loud.length === 0
                text: fileNotices.loud.length > 3 ? (fileNotices.loud.length - 3) + " more\u2026" : "Files of two agents\u2026"
                onClicked: app.collisions.panelOpen = true
            }
        }
        QQC2.Label {
            objectName: "stepListsHint"
            visible: app.progress.supported && app.progress.offHint
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing * 2
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: "No agent keeps a step list. Turn it on in Settings."
            font: Kirigami.Theme.smallFont
            opacity: 0.7
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.ItemDelegate {
            id: limitsRow
            objectName: "limitsRow"
            readonly property string figures: app.limits.revision >= 0 ? app.limits.summary(app.limits.now) : ""
            Layout.fillWidth: true
            visible: app.limits.supported && figures !== ""
            onClicked: sidebar.usageRequested()
            contentItem: RowLayout {
                QQC2.Label { text: "Limits" }
                QQC2.Label { objectName: "limitsSummary"; Layout.fillWidth: true; horizontalAlignment: Text.AlignRight; elide: Text.ElideRight; textFormat: Text.PlainText; text: limitsRow.figures; opacity: 0.8 }
            }
        }
        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            objectName: "usageRow"
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "usage" && app.selectedAgentId === ""
            onClicked: sidebar.usageRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "office-chart-bar"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Usage"; Layout.fillWidth: true }
            }
        }
        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            objectName: "machineRow"
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "machine" && app.selectedAgentId === ""
            onClicked: sidebar.machineRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "utilities-system-monitor"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Machine"; Layout.fillWidth: true }
            }
        }
        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            objectName: "skillsRow"
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "skills" && app.selectedAgentId === ""
            onClicked: sidebar.skillsRequested()
            contentItem: RowLayout {
                Kirigami.Icon { source: "plugins"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Skills & Plugins"; Layout.fillWidth: true; elide: Text.ElideRight }
            }
        }
        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: sidebar.section === "settings" && app.selectedAgentId === "" && app.settingsSection === "hosts"
            onClicked: sidebar.settingsRequested("hosts")
            contentItem: RowLayout {
                Kirigami.Icon { source: "network-server"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Hosts"; Layout.fillWidth: true }
                QQC2.Label { textFormat: Text.PlainText; text: app.hostCount; opacity: 0.7 }
            }
        }
        QQC2.ItemDelegate {
            topPadding: sidebar.rowPadding
            bottomPadding: sidebar.rowPadding
            font: Kirigami.Theme.defaultFont
            Layout.fillWidth: true
            highlighted: (sidebar.section === "settings" && app.selectedAgentId === "") && app.settingsSection !== "hosts"
            onClicked: sidebar.settingsRequested("")
            contentItem: RowLayout {
                Kirigami.Icon { source: "configure"; implicitWidth: sidebar.rowIcon; implicitHeight: implicitWidth }
                QQC2.Label { text: "Settings"; Layout.fillWidth: true }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing
            Rectangle {
                implicitWidth: Kirigami.Units.gridUnit * 0.6; implicitHeight: implicitWidth; radius: width / 2
                color: app.connectionState === "connected" ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.negativeTextColor
            }
            QQC2.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                text: app.connectionState === "connected" ? "Core " + app.coreVersion : app.connectionState === "connecting" ? "Connecting to Core..." : "Core not connected"
            }
        }
    }
}
