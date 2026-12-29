import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One agent. Terminal first: a header row, at most one banner row, then the terminal fills the rest, with a thin strip of
/// icons beside it. A panel opens over the terminal and never changes its size.
Rectangle {
    id: page
    color: Look.page
    function finish() { header.finishAgent() }
    property var agent: ({})
    signal linkRequested()
    signal openSettings(string name)

    /// What the strip offers, top to bottom. A new panel is one entry here; `fills` adds a button that widens it to
    /// the whole terminal area.
    readonly property bool hasPull: app.pulls.revision >= 0 && app.pulls.has(agent.id || "")
    // "Stop following" takes the panel away: it must not stay counted as open.
    onHasPullChanged: if (!hasPull && app.panel === "pull") app.closePanel()
    /// What was refused is said on the page of the agent it was about.
    readonly property string agentId: agent.id || ""
    onAgentIdChanged: { retryError.text = ""; lookingAt = ""; takeEngineAsk() }
    // The engines of the agent (docs/api.md "Switching the engine"). `lookingAt` is the tab that was chosen: empty for the
    // working one, which also comes to the front with every switch.
    property string lookingAt: ""
    readonly property var engineTabs: app.engineSwitch.supported ? agent.engines || [] : []
    readonly property var pausedTab: engineTabs.find(tab => tab.agent === lookingAt && !tab.working) || null
    readonly property string workingEngine: agent.agent || ""
    onWorkingEngineChanged: lookingAt = ""
    onPausedTabChanged: if (pausedTab) terminals.pausedTabShown()
    readonly property bool switchOffered: ["preparing", "review", "done"].indexOf(agent.state) < 0
    /// The sheet for going on with `engine`; every way to switch by hand comes here.
    function continueWith(engine, name) { engineSheet.ask(agent, engine, name) }
    Connections {
        target: app
        function onTerminalAsked(id) { if (id === page.agentId) page.lookingAt = "" }
    }
    // A sidebar row asked for the engines of this agent before its page was shown: the header's menu opens them.
    function takeEngineAsk() {
        if (agentId === "" || app.engineAskId !== agentId) return
        app.engineAskTaken()
        header.askEngines()
    }
    Connections { target: app; function onEngineAskChanged() { page.takeEngineAsk() } }
    Component.onCompleted: takeEngineAsk()
    Connections {
        target: app.engineSwitch
        // The sheet and the paused tab say their own failures.
        function onFailed(id, call, message) {
            if (id === page.agentId && call !== "sessions.switch_engine" && call !== "sessions.conversation") { retryError.text = app.plainText(message); retryError.call = call }
        }
        function onAnswered(session) { if (session.id === page.agentId && retryError.call === "sessions.on_limit") retryError.text = "" }
    }
    function retry() {
        const id = agentId
        retryError.text = ""
        retryError.call = ""
        app.call("sessions.retry", { id: id }, function(ok, r, m) { if (!ok && page.agentId === id) retryError.text = m })
    }
    // Each part only with its capability.
    readonly property var insightPanels: [
        { name: "files", title: "Files", icon: "document-multiple", width: Kirigami.Units.gridUnit * 30, content: filesPanel, fills: true, shown: app.files.supported },
        { name: "environment", title: "Environment", icon: "utilities-terminal-symbolic", width: Kirigami.Units.gridUnit * 30, content: environmentPanel, fills: true, shown: app.toolbox.supported || app.account.supported },
        { name: "servers", title: "Servers", icon: "network-server", width: Kirigami.Units.gridUnit * 30, content: serversPanel, fills: true, shown: app.servers.supported },
        { name: "bundles", title: "Log bundles", icon: "package-x-generic", width: Kirigami.Units.gridUnit * 28, content: bundlesPanel, fills: true, shown: app.bundles.supported }
    ].filter(p => p.shown)
    Component { id: filesPanel; FilesTab { agent: page.agent } }
    Component { id: environmentPanel; EnvironmentTab { agent: page.agent } }
    Component { id: serversPanel; ServersTab { agent: page.agent } }
    Component { id: bundlesPanel; BundlesTab { agent: page.agent } }
    readonly property var panels: basePanels.concat(insightPanels, hasPull ? [{ name: "pull", title: "Pull request", icon: "vcs-merge-request", width: Kirigami.Units.gridUnit * 30, content: pullPanel, fills: true }] : [])
    Component { id: pullPanel; PullTab { agent: page.agent; onFinishRequested: { app.closePanel(); page.finish() } } }
    readonly property var basePanels: [
        { name: "brief", title: "Brief", icon: "view-list-text", width: Kirigami.Units.gridUnit * 24, content: briefPanel },
        { name: "diff", title: "Diff", icon: "vcs-diff", width: Kirigami.Units.gridUnit * 40, content: diffPanel },
        { name: "rules", title: "Rules", icon: "format-list-unordered", width: Kirigami.Units.gridUnit * 24, content: rulesPanel },
        { name: "info", title: "Info", icon: "documentinfo", width: Kirigami.Units.gridUnit * 24, content: infoPanel },
        { name: "workers", title: "Workers", icon: "distribute-graph-directed", width: Kirigami.Units.gridUnit * 40, content: workersPanel, fills: true }
    ]
    Component { id: briefPanel; BriefTab { agent: page.agent; onLinkRequested: page.linkRequested() } }
    Component { id: diffPanel; DiffTab { agent: page.agent } }
    Component { id: rulesPanel; RulesTab { agent: page.agent } }
    Component { id: infoPanel; InfoTab { agent: page.agent; onLinkRequested: page.linkRequested() } }
    Component { id: workersPanel; WorkersTab {} }

    // Where the keyboard goes when the dropdown closes by itself: typing here does nothing, and Return opens nothing.
    Item { id: keyboardRest; objectName: "keyboardRest"; activeFocusOnTab: false }
    Connections { target: app.question; function onClosedByItself() { keyboardRest.forceActiveFocus() } }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        AgentHeader {
            id: header
            Layout.fillWidth: true
            agent: page.agent
            onLinkRequested: page.linkRequested()
            onRetryRequested: page.retry()
            onContinueAsked: (engine, name) => page.continueWith(engine, name)
        }
        AccountLine {
            objectName: "agentAccount"
            Layout.fillWidth: true
            Layout.topMargin: -Look.m // into the header's spare room: the terminal keeps more of the window
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            account: page.agent.account || ({})
        }
        // One quiet line when other agents already work in this agent's folder. Nothing is blocked.
        Words {
            objectName: "otherAgentsNote"
            visible: !!page.agent.otherAgentsNote
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.bottomMargin: Look.s
            text: page.agent.otherAgentsNote || ""
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            quiet: true
            small: true
        }
        // Always on the page: what the kind does without asking, then who opened the agent. Hidden when both are empty.
        Words {
            objectName: "agentNotes"
            visible: text !== ""
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.bottomMargin: Look.s
            text: [app.kindByWire[page.agent.agent] ? app.kindByWire[page.agent.agent].asks_less || "" : "", page.agent.openedByNote || ""]
                .filter(line => line !== "").join("\n")
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            quiet: true
            small: true
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
        AgentBanner {
            Layout.fillWidth: true
            agent: page.agent
        }
        CopyRemovedBar {
            Layout.fillWidth: true
            agent: page.agent
        }

        // The whole reason a failed agent gave, selectable, with Retry. A long one scrolls: the terminal keeps its room.
        Rectangle {
            id: failure
            visible: page.agent.state === "failed" && !!page.agent.failureReason
            Layout.fillWidth: true
            implicitHeight: visible ? failureGrid.implicitHeight + Look.m * 2 : 0
            color: Qt.tint(Look.page, Look.toneWash("bad"))
            Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }
            GridLayout {
                id: failureGrid
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.xl; rightMargin: Look.xl }
                columns: failure.width > Look.size(720) ? 2 : 1
                columnSpacing: Look.l
                rowSpacing: Look.s
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Look.m
                    Glyph { source: "dialog-error"; color: Look.toneInk("bad"); Layout.alignment: Qt.AlignTop }
                    Flickable {
                        id: reasonScroll
                        Layout.fillWidth: true
                        Layout.preferredHeight: Math.min(reason.implicitHeight, Math.floor(page.height * 0.22))
                        contentWidth: width
                        contentHeight: reason.implicitHeight
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        acceptedButtons: Qt.NoButton // a drag selects
                        QQC2.ScrollBar.vertical: ThinBar {}
                        TextEdit {
                            id: reason
                            objectName: "failureReason"
                            width: reasonScroll.width - Look.m
                            readOnly: true
                            selectByMouse: true
                            activeFocusOnTab: true
                            textFormat: TextEdit.PlainText
                            wrapMode: TextEdit.Wrap
                            text: page.agent.failureReason || ""
                            color: Look.ink
                            selectionColor: Brand.signalOrange
                            selectedTextColor: Brand.carbon
                            font.pixelSize: Look.text
                            Accessible.name: "Why the agent failed"
                        }
                    }
                }
                Flow {
                    Layout.alignment: Qt.AlignRight | Qt.AlignTop
                    Layout.fillWidth: failureGrid.columns === 1
                    layoutDirection: Qt.RightToLeft
                    spacing: Look.s
                    ActionButton {
                        objectName: "failureRetry"
                        text: "Retry"
                        icon.name: "view-refresh"
                        onClicked: page.retry()
                    }
                    ActionButton {
                        objectName: "failureOpenSettings"
                        // Core words these as "claude was not found..." or "The path of claude in Settings: ..."
                        visible: /^(claude|codex|opencode) was not found/.test(page.agent.failureReason || "") || (page.agent.failureReason || "").indexOf("in Settings") >= 0
                        text: "Open Settings"
                        icon.name: "configure"
                        onClicked: page.openSettings("general")
                    }
                    ActionButton {
                        objectName: "failureDiscard"
                        visible: page.agent.isScratch !== true // a scratch agent already has Finish & discard in the header
                        text: "Discard"
                        icon.name: "edit-delete"
                        onClicked: failedDiscard.open()
                    }
                }
            }
        }
        Words {
            id: retryError
            objectName: "agentError"
            property string call: "" // whose failure it says
            visible: text !== ""
            color: Look.toneInk("bad")
            wrapMode: Text.Wrap
            maximumLineCount: 3
            elide: Text.ElideRight
            Layout.fillWidth: true
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            Layout.topMargin: Look.s
            Layout.bottomMargin: Look.s
        }

        AgentNotices {
            Layout.fillWidth: true
            agent: page.agent
            limit: Math.floor(page.height * 0.45)
            offered: page.switchOffered
            onContinueAsked: (engine, name) => page.continueWith(engine, name)
        }
        SwitchBar {
            Layout.fillWidth: true
            agent: page.agent
            onGapsFound: (engine, name, gaps) => engineSheet.askGaps(page.agent, engine, name, gaps, "now")
        }

        EngineTabs {
            visible: app.engineSwitch.supported && !!page.agent.id
            Layout.fillWidth: true
            agentId: page.agentId
            tabs: page.engineTabs
            shownAgent: page.pausedTab ? page.lookingAt : page.workingEngine
            offered: page.switchOffered
            switching: !!page.agent.switchPhase
            onPicked: (engine) => {
                page.lookingAt = engine === page.workingEngine ? "" : engine
                if (page.lookingAt === "") Qt.callLater(terminals.focusTerminal)
            }
            onAddAsked: (engine, name) => page.continueWith(engine, name)
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true
                // Hidden, not resized, while another engine's tab is read: the terminal goes on as it was.
                TerminalTab { anchors.fill: parent; visible: !page.pausedTab; agent: page.agent; covered: panel.covered; coveredTop: dropdown.covered }
                PausedEngine {
                    anchors.fill: parent
                    visible: !!page.pausedTab
                    agentId: page.agentId
                    tab: page.pausedTab || ({})
                    offered: page.switchOffered
                    switching: !!page.agent.switchPhase
                    covered: panel.covered
                    onContinueAsked: (engine, name) => page.continueWith(engine, name)
                }
                AgentPanel {
                    id: panel
                    anchors.fill: parent
                    panels: page.panels
                    agent: page.agent
                }
                QuestionDropdown {
                    id: dropdown
                    onTerminalAsked: page.lookingAt = ""
                    anchors { left: parent.left; right: parent.right; top: parent.top }
                    /// Six tenths of the terminal area at most; what is longer scrolls.
                    maximumHeight: Math.floor(parent.height * 0.6)
                }
            }
            AgentPanelStrip { Layout.fillHeight: true; panels: page.panels }
        }
    }
    EngineSheet { id: engineSheet; onDone: (id) => { if (id === page.agentId) page.lookingAt = "" } }
    DiscardDialog { id: failedDiscard }
    Binding { target: failedDiscard; property: "agent"; value: page.agent; when: !failedDiscard.visible; restoreMode: Binding.RestoreNone }
}
