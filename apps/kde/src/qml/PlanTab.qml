import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Item {
    id: tab
    property var agent: ({})
    property bool active: true
    // While the plan gate is on and the plan is not approved the agent is gated in every state (an approval answered during
    // planning returns it to planning), so Approve stays reachable whatever the state, once there is a plan to approve.
    readonly property bool gated: agent.planFirst === true && agent.planApproved !== true
    readonly property bool hasPlan: planText.result !== null && !!planText.result.markdown
    readonly property bool reviewable: agent.waitingReason === "plan_ready" || (gated && hasPlan)

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            QQC2.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: agent.waitingReason === "plan_ready" ? "The agent is waiting for you to approve this plan." : tab.reviewable ? "The agent is held to read-only until you approve this plan." : "The agent's plan"
                opacity: 0.8
            }
            QQC2.Button { enabled: tab.reviewable; text: "Request changes..."; onClicked: changes.open() }
            PrimaryButton {
                objectName: "approvePlan"
                enabled: tab.reviewable
                text: "Approve plan"
                icon.name: "dialog-ok"
                onClicked: app.call("sessions.approve_plan", { id: tab.agent.id }, function(ok, r, m) { err.text = ok ? "" : m })
            }
        }
        Kirigami.InlineMessage { id: err; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }
        Kirigami.Separator { Layout.fillWidth: true }
        RemoteText {
            id: planText
            active: tab.active
            Layout.fillWidth: true
            Layout.fillHeight: true
            method: "sessions.plan"
            agentId: tab.agent.id || ""
            reloadKey: tab.agent.state + "|" + tab.agent.waitingReason + "|" + tab.agent.planApproved
            emptyTitle: "No plan yet"
            emptyText: "Agents that start plan-first write their plan here. This one has not produced one."
            isEmpty: function(r) { return !r || !r.markdown }
            delegate: MarkdownPane {}
        }
    }
    RequestChangesDialog { id: changes; agent: tab.agent }
}
