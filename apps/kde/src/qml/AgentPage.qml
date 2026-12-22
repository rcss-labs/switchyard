import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One agent. Terminal first: a header row, at most one banner row, a tab row, then the terminal fills the rest.
Item {
    id: page
    property var agent: ({})
    signal linkRequested()
    signal openSettings(string name)
    readonly property string tab: tabs.currentTab
    readonly property bool hasAgent: agent && agent.id !== undefined

    readonly property var tabNames: ["terminal", "brief", "plan", "diff", "approvals", "rules", "info"]
    readonly property var tabLabels: ["Terminal", "Brief", "Plan", "Diff", "Approvals", "Rules", "Info"]

    function showTab(name) { const i = tabNames.indexOf(name); if (i >= 0) tabs.currentIndex = i }
    Connections {
        target: app
        function onTabRequested() { if (app.requestedTab !== "") page.showTab(app.requestedTab) }
    }
    // Each agent remembers its own tab, also across restarts.
    onAgentChanged: if (agent && agent.id !== undefined && page.lastAgentId !== agent.id) {
        page.lastAgentId = String(agent.id)
        tabs.currentIndex = Math.max(0, tabNames.indexOf(app.tabFor(page.lastAgentId)))
    }
    property string lastAgentId: ""

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        AgentHeader {
            Layout.fillWidth: true
            agent: page.agent
            onLinkRequested: page.linkRequested()
            onShowTab: (name) => page.showTab(name)
        }
        Kirigami.Separator { Layout.fillWidth: true }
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
            onShowTab: (name) => page.showTab(name)
        }

        // The whole reason a failed agent gave, selectable, with Retry.
        Rectangle {
            id: failure
            visible: page.agent.state === "failed" && !!page.agent.failureReason && page.agent.needsProjectConsent !== true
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

        // Tabs with branch and source on the same row.
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.smallSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.largeSpacing
            QQC2.TabBar {
                id: tabs
                readonly property string currentTab: page.tabNames[currentIndex] || "terminal"
                background: null
                // Read the tab from the index, not from currentTab: that binding may not have updated yet when this runs, which saved
                // the previous tab. A negative index is the tab bar being torn down.
                onCurrentIndexChanged: if (currentIndex >= 0 && page.hasAgent && page.lastAgentId === String(page.agent.id)) app.setTab(page.lastAgentId, page.tabNames[currentIndex])
                Repeater {
                    model: page.tabLabels
                    QQC2.TabButton {
                        required property string modelData
                        required property int index
                        text: index === 4 && page.agent.pendingApprovalCount > 0 ? modelData + " (" + page.agent.pendingApprovalCount + ")" : modelData
                        width: implicitWidth
                    }
                }
            }
            Item { Layout.fillWidth: true; Layout.minimumWidth: 0; Layout.preferredWidth: 0 }
            RowLayout {
                visible: page.agent.branch !== undefined && page.agent.branch !== ""
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 24
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Icon { source: "vcs-branch"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
                QQC2.Label {
                    textFormat: Text.PlainText
                    text: page.agent.branch + (page.agent.baseBranch ? " (from " + page.agent.baseBranch + ")" : "")
                    font.family: "monospace"
                    elide: Text.ElideMiddle
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 24
                }
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }

        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: tabs.currentIndex
            TerminalTab { agent: page.agent; active: page.tab === "terminal" }
            BriefTab { agent: page.agent; active: page.tab === "brief"; onLinkRequested: page.linkRequested() }
            PlanTab { agent: page.agent; active: page.tab === "plan" }
            DiffTab { agent: page.agent; active: page.tab === "diff" }
            ApprovalsTab { agent: page.agent }
            RulesTab { agent: page.agent; active: page.tab === "rules" }
            InfoTab { agent: page.agent }
        }
    }
    DiscardDialog { id: failedDiscard; agent: page.agent }
}
