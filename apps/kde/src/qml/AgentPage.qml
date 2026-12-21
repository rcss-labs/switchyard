import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One agent. Terminal first: a header row, at most one banner row, a tab row, then the terminal fills the rest.
Item {
    id: page
    property var agent: ({})
    signal linkRequested()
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
        AgentBanner {
            Layout.fillWidth: true
            agent: page.agent
            onShowTab: (name) => page.showTab(name)
        }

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
                onCurrentIndexChanged: if (page.hasAgent && page.lastAgentId === String(page.agent.id)) app.setTab(page.lastAgentId, currentTab)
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
            Item { Layout.fillWidth: true }
            RowLayout {
                visible: page.agent.branch !== undefined && page.agent.branch !== ""
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Icon { source: "vcs-branch"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
                QQC2.Label {
                    text: page.agent.branch + (page.agent.baseBranch ? " (from " + page.agent.baseBranch + ")" : "")
                    font.family: "monospace"
                    elide: Text.ElideMiddle
                    Layout.maximumWidth: Kirigami.Units.gridUnit * 24
                }
            }
            QQC2.Label {
                visible: page.agent.sourceUrl !== undefined && page.agent.sourceUrl !== ""
                text: "<a href=\"" + page.agent.sourceUrl + "\">" + (page.agent.sourceExternalId || "Source") + "</a>"
                textFormat: Text.StyledText
                onLinkActivated: (link) => Qt.openUrlExternally(link)
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }

        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: tabs.currentIndex
            TerminalTab { agent: page.agent; active: page.tab === "terminal" }
            BriefTab { agent: page.agent; onLinkRequested: page.linkRequested() }
            PlanTab { agent: page.agent }
            DiffTab { agent: page.agent }
            ApprovalsTab { agent: page.agent }
            RulesTab { agent: page.agent }
            InfoTab { agent: page.agent }
        }
    }
}
