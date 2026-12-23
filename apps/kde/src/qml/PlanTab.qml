import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Item {
    id: tab
    property var agent: ({})
    property bool active: true
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RemoteText {
            id: planText
            active: tab.active
            Layout.fillWidth: true
            Layout.fillHeight: true
            method: "sessions.plan"
            agentId: tab.agent.id || ""
            reloadKey: tab.agent.state + "|" + tab.agent.waitingReason
            emptyTitle: "No plan yet"
            emptyText: "This agent has not written a plan."
            isEmpty: function(r) { return !r || !r.markdown }
            delegate: MarkdownPane {}
        }
    }
}
