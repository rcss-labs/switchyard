import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// At most one row, and only when the agent needs something (design 12.1 and 12.4 screen 4).
Rectangle {
    id: banner
    property var agent: ({})
    signal showTab(string name)

    readonly property string kind: {
        const a = agent
        if (!a || a.state === undefined) return ""
        if (a.pendingApprovalCount > 0) return "approval"
        if (a.waitingReason === "plan_ready") return "plan"
        if (a.waitingReason === "credentials_unavailable") return "credentials"
        if (a.waitingReason === "question") return "question"
        if (a.state === "failed") return "failed"
        if (a.state === "preparing") return "preparing"
        if (a.state === "review" && a.prUrl) return "review"
        return ""
    }
    visible: kind !== ""
    Layout.preferredHeight: visible ? Kirigami.Units.gridUnit * 2.6 : 0
    implicitHeight: visible ? Kirigami.Units.gridUnit * 2.6 : 0
    color: kind === "approval" ? Brand.signalOrange
         : kind === "failed" || kind === "credentials" ? Kirigami.Theme.negativeBackgroundColor
         : kind === "plan" || kind === "review" || kind === "preparing" ? Qt.rgba(Brand.infoBlue.r, Brand.infoBlue.g, Brand.infoBlue.b, 0.20)
         : Kirigami.Theme.neutralBackgroundColor
    readonly property color ink: kind === "approval" ? Brand.carbon : Kirigami.Theme.textColor

    function decide(decision, note) {
        app.decideApproval(agent.firstApprovalId, decision, note || "", function(ok, res, message) {
            if (!ok) errorText.text = message
        })
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Kirigami.Units.largeSpacing
        anchors.rightMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        QQC2.BusyIndicator { visible: banner.kind === "preparing"; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
        QQC2.Label {
            Layout.fillWidth: true
            elide: Text.ElideRight
            color: banner.ink
            font.bold: true
            text: {
                switch (banner.kind) {
                case "approval": return "Approval needed: " + banner.agent.firstApprovalLabel + " - " + banner.agent.firstApprovalDetail
                    + (banner.agent.pendingApprovalCount > 1 ? "  (+" + (banner.agent.pendingApprovalCount - 1) + " more)" : "")
                case "plan": return "Plan ready for review"
                case "credentials": return "Credentials unavailable: the agent is paused until credentials can be issued again"
                case "question": return "The agent has a question. Answer it in the terminal."
                case "failed": return "This agent failed. Retry it or check the terminal output."
                case "preparing": return "Preparing the workspace..."
                case "review": return "Draft pull request is open and waiting for review"
                }
                return ""
            }
        }
        QQC2.Label { id: errorText; color: Kirigami.Theme.negativeTextColor; visible: text !== ""; elide: Text.ElideRight; Layout.maximumWidth: Kirigami.Units.gridUnit * 14 }

        // approval actions: once / this agent / always / deny
        Repeater {
            model: banner.kind === "approval" ? [
                { text: "Allow once", decision: "once" },
                { text: "Allow for this agent", decision: "session" },
                { text: "Always", decision: "always" }
            ] : []
            QQC2.Button {
                required property var modelData
                text: modelData.text
                onClicked: banner.decide(modelData.decision)
                Accessible.description: modelData.decision === "always" ? "Adds an allow rule to the policy; needs admin unlock" : ""
            }
        }
        QQC2.Button { visible: banner.kind === "approval"; text: "Deny..."; onClicked: deny.open() }

        QQC2.Button { visible: banner.kind === "plan"; text: "View plan"; onClicked: banner.showTab("plan") }
        QQC2.Button { visible: banner.kind === "plan"; text: "Request changes..."; onClicked: changes.open() }
        PrimaryButton {
            visible: banner.kind === "plan"
            text: "Approve plan"
            icon.name: "dialog-ok"
            onClicked: app.call("sessions.approve_plan", { id: banner.agent.id }, function(ok, r, m) { if (!ok) errorText.text = m })
        }
        QQC2.Button { visible: banner.kind === "question"; text: "Open terminal"; onClicked: banner.showTab("terminal") }
        QQC2.Button { visible: banner.kind === "failed"; text: "Retry"; onClicked: app.call("sessions.retry", { id: banner.agent.id }, function(ok, r, m) { if (!ok) errorText.text = m }) }
        QQC2.Button { visible: banner.kind === "review"; text: "Open PR"; onClicked: Qt.openUrlExternally(banner.agent.prUrl) }
    }

    DenyDialog { id: deny; onDenied: (note) => banner.decide("deny", note) }
    RequestChangesDialog { id: changes; agent: banner.agent }
}
