import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One agent. Terminal first: a header row, at most one banner row, then the terminal fills the rest, with a thin strip of
/// icons beside it. A panel opens over the terminal and never changes its size.
Item {
    id: page
    function finish() { header.finishAgent() }
    property var agent: ({})
    signal linkRequested()
    signal openSettings(string name)

    /// What the strip offers, top to bottom. A new panel is one entry here; `fills` adds a button that widens it to
    /// the whole terminal area.
    readonly property bool hasPull: app.pulls.revision >= 0 && app.pulls.has(agent.id || "")
    // Each part only with its capability.
    readonly property var insightPanels: [
        { name: "files", title: "Files", icon: "document-multiple", width: Kirigami.Units.gridUnit * 30, content: filesPanel, fills: true, shown: app.files.supported },
        { name: "environment", title: "Environment", icon: "utilities-terminal", width: Kirigami.Units.gridUnit * 30, content: environmentPanel, fills: true, shown: app.toolbox.supported || app.account.supported },
        { name: "bundles", title: "Log bundles", icon: "package-x-generic", width: Kirigami.Units.gridUnit * 28, content: bundlesPanel, fills: true, shown: app.bundles.supported }
    ].filter(p => p.shown)
    Component { id: filesPanel; FilesTab { agent: page.agent } }
    Component { id: environmentPanel; EnvironmentTab { agent: page.agent } }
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
        }
        Kirigami.Separator { Layout.fillWidth: true }
        AccountMarks {
            objectName: "agentAccount"
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            account: page.agent.account || ({})
        }
        // One quiet line when other agents already work in this agent's folder. Nothing is blocked.
        QQC2.Label {
            objectName: "otherAgentsNote"
            visible: !!page.agent.otherAgentsNote
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            text: page.agent.otherAgentsNote || ""
            textFormat: Text.PlainText
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            opacity: 0.8
            font: Kirigami.Theme.smallFont
        }
        AgentBanner {
            Layout.fillWidth: true
            agent: page.agent
        }
        CopyRemovedBar {
            Layout.fillWidth: true
            agent: page.agent
        }

        // The whole reason a failed agent gave, selectable, with Retry.
        Rectangle {
            id: failure
            visible: page.agent.state === "failed" && !!page.agent.failureReason
            Layout.fillWidth: true
            implicitHeight: visible ? failureRow.implicitHeight + Kirigami.Units.largeSpacing * 2 : 0
            color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(Kirigami.Theme.negativeTextColor.r, Kirigami.Theme.negativeTextColor.g, Kirigami.Theme.negativeTextColor.b, 0.10))
            RowLayout {
                id: failureRow
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Kirigami.Units.largeSpacing; rightMargin: Kirigami.Units.largeSpacing }
                spacing: Kirigami.Units.largeSpacing
                Kirigami.Icon { source: "dialog-error"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth; Layout.alignment: Qt.AlignTop }
                QQC2.TextArea {
                    objectName: "failureReason"
                    Layout.fillWidth: true
                    readOnly: true
                    selectByMouse: true
                    background: null
                    padding: 0
                    wrapMode: TextEdit.Wrap
                    text: page.agent.failureReason || ""
                }
                QQC2.Button {
                    objectName: "failureDiscard"
                    visible: page.agent.isScratch !== true // a scratch agent already has Finish & discard in the header
                    text: "Discard"
                    icon.name: "edit-delete"
                    Layout.alignment: Qt.AlignTop
                    onClicked: failedDiscard.open()
                }
                QQC2.Button {
                    objectName: "failureOpenSettings"
                    // Core words these as "claude was not found..." or "The path of claude in Settings: ..."
                    visible: /^(claude|codex) was not found/.test(page.agent.failureReason || "") || (page.agent.failureReason || "").indexOf("in Settings") >= 0
                    text: "Open Settings"
                    icon.name: "configure"
                    Layout.alignment: Qt.AlignTop
                    onClicked: page.openSettings("general")
                }
                QQC2.Button {
                    id: failureRetry
                    objectName: "failureRetry"
                    text: "Retry"
                    icon.name: "view-refresh"
                    Layout.alignment: Qt.AlignTop
                    onClicked: app.call("sessions.retry", { id: page.agent.id }, function(ok, r, m) { if (!ok) retryError.text = m })
                }
            }
        }
        QQC2.Label { id: retryError; visible: text !== ""; color: Kirigami.Theme.negativeTextColor; Layout.leftMargin: Kirigami.Units.largeSpacing; wrapMode: Text.Wrap; Layout.fillWidth: true }

        AgentNotices {
            Layout.fillWidth: true
            agent: page.agent
            limit: Math.floor(page.height * 0.45)
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true
                TerminalTab { anchors.fill: parent; agent: page.agent; covered: panel.covered; coveredTop: dropdown.covered }
                AgentPanel {
                    id: panel
                    anchors.fill: parent
                    panels: page.panels
                    agent: page.agent
                }
                QuestionDropdown {
                    id: dropdown
                    anchors { left: parent.left; right: parent.right; top: parent.top }
                    /// Six tenths of the terminal area at most; what is longer scrolls.
                    maximumHeight: Math.floor(parent.height * 0.6)
                }
            }
            AgentPanelStrip { Layout.fillHeight: true; panels: page.panels }
        }
    }
    DiscardDialog { id: failedDiscard; agent: page.agent }
}
