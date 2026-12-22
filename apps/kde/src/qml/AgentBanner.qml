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
        if (a.needsProjectConsent === true) return "consent"
        if (a.pendingApprovalCount > 0) return "approval"
        if (app.directTerminal && a.waitingReason === "interrupted") return "interrupted"
        if (app.directTerminal && a.waitingReason === "terminal") return "terminal"
        if (a.waitingReason === "plan_ready") return "plan"
        if (a.waitingReason === "credentials_unavailable") return "credentials"
        if (a.waitingReason === "question") return "question"
        if (a.state === "failed" && !a.failureReason) return "failed" // with a reason, AgentPage shows it in full, with Retry
        if (a.state === "preparing") return "preparing"
        if (a.state === "review" && a.prUrl) return "review"
        return ""
    }
    visible: kind !== ""
    readonly property real rowHeight: Kirigami.Units.gridUnit * 2.6
    // What approving really opens, in full, under the buttons it belongs to.
    readonly property string warning: kind === "approval" && agent && agent.firstApprovalWarning ? agent.firstApprovalWarning : ""
    // The folder that allowing for the session opens: what it opens is said in full under the buttons.
    readonly property var folder: kind === "approval" && agent && agent.firstApprovalFolder && agent.firstApprovalFolder.shownPath ? agent.firstApprovalFolder : null
    // The approval banner has the text and the buttons side by side when the window is wide enough and one above the other
    // when it is not, so no button is ever cut off or pushed out of the window. Its full text stays on the Approvals tab.
    readonly property real approvalMargin: Kirigami.Units.largeSpacing
    readonly property bool sideBySide: approvalBlock.width - head.columnSpacing >= Kirigami.Units.gridUnit * 18 + actions.wanted
    readonly property real contentHeight: kind === "approval" ? approvalBlock.implicitHeight + Kirigami.Units.smallSpacing * 2 : rowHeight
    Layout.preferredHeight: visible ? contentHeight : 0
    implicitHeight: visible ? contentHeight : 0
    property string errorMessage: ""
    // Tinted background with a coloured accent bar. Orange is kept for the one primary button.
    readonly property color accent: kind === "approval" ? Brand.signalOrange
         : kind === "failed" || kind === "credentials" || kind === "consent" ? Kirigami.Theme.negativeTextColor
         : kind === "plan" || kind === "review" || kind === "preparing" || kind === "interrupted" ? Brand.infoBlue
         : Kirigami.Theme.neutralTextColor
    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(accent.r, accent.g, accent.b, 0.16))
    readonly property color ink: Kirigami.Theme.textColor
    Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Kirigami.Units.smallSpacing; color: banner.accent }
    Kirigami.Separator { anchors { left: parent.left; right: parent.right; bottom: parent.bottom } }

    readonly property var alsoParts: agent && agent.firstApprovalAlso ? agent.firstApprovalAlso : []

    function decide(decision, note, openFolder) {
        app.decideApproval(agent.firstApprovalId, decision, note || "", function(ok, res, message) {
            if (!ok) banner.errorMessage = message
        }, openFolder === true)
    }

    ColumnLayout {
        id: approvalBlock
        visible: banner.kind === "approval"
        anchors { left: parent.left; right: parent.right; top: parent.top }
        anchors.leftMargin: banner.approvalMargin + Kirigami.Units.smallSpacing
        anchors.rightMargin: banner.approvalMargin
        anchors.topMargin: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing

        GridLayout {
            id: head
            Layout.fillWidth: true
            columns: banner.sideBySide ? 2 : 1
            columnSpacing: Kirigami.Units.largeSpacing
            rowSpacing: Kirigami.Units.smallSpacing

            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.alignment: Qt.AlignTop
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    QQC2.Label {
                        textFormat: Text.PlainText
                        font.bold: true
                        text: "Approval needed: " + (banner.agent.firstApprovalLabel || "")
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                    }
                    QQC2.Label {
                        textFormat: Text.PlainText
                        objectName: "bannerAlso"
                        visible: banner.kind === "approval" && banner.alsoParts.length > 0
                        opacity: 0.85
                        text: "+" + banner.alsoParts.length + (banner.alsoParts.length === 1 ? " more part" : " more parts")
                        HoverHandler { id: alsoHover }
                        QQC2.ToolTip.visible: alsoHover.hovered
                        QQC2.ToolTip.text: app.plainText("Allowing covers the whole command:\n" + banner.alsoParts.map(p => p.capabilityLabel + ": " + p.detail).join("\n"))
                    }
                }
                QQC2.Label {
                    id: approvalDetail
                    objectName: "approvalDetail"
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    // Two lines when the text has the row to itself, one above the buttons: the tooltip and the Approvals tab have all of it.
                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                    maximumLineCount: banner.sideBySide ? 2 : 1
                    elide: Text.ElideRight
                    color: banner.ink
                    font.family: "monospace"
                    text: banner.kind === "approval" ? (banner.agent.firstApprovalDetail || "")
                        + (banner.agent.pendingApprovalCount > 1 ? "  (+" + (banner.agent.pendingApprovalCount - 1) + " more)" : "") : ""
                    HoverHandler { id: detailHover }
                    QQC2.ToolTip.visible: detailHover.hovered && approvalDetail.truncated
                    QQC2.ToolTip.delay: 400
                    QQC2.ToolTip.text: app.plainText(approvalDetail.text + banner.alsoParts.map(p => "\n" + p.capabilityLabel + ": " + p.detail).join(""))
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    color: Kirigami.Theme.negativeTextColor
                    visible: text !== ""
                    wrapMode: Text.Wrap
                    text: banner.errorMessage
                }
            }

            // Approval actions: once (primary) / this agent / always / deny. With a folder: the folder for the session
            // (primary), only this file, deny. They wrap when the row is too narrow for them.
            Flow {
                id: actions
                // What the buttons need on one line.
                readonly property real wanted: {
                    let total = 0, count = 0
                    for (const child of children) if (child.visible) { total += child.implicitWidth; ++count }
                    return total + Math.max(0, count - 1) * spacing
                }
                Layout.fillWidth: !banner.sideBySide
                Layout.preferredWidth: banner.sideBySide ? wanted : -1
                Layout.alignment: Qt.AlignTop | (banner.sideBySide ? Qt.AlignRight : Qt.AlignLeft)
                spacing: Kirigami.Units.smallSpacing

                PrimaryButton {
                    objectName: "allowFolderButton"
                    visible: banner.folder !== null
                    text: banner.folder ? "Allow " + banner.folder.buttonName + " for this session" : ""
                    width: Math.min(implicitWidth, actions.width)
                    onClicked: banner.decide("session", "", true)
                    HoverHandler { id: folderHover }
                    QQC2.ToolTip.visible: folderHover.hovered
                    QQC2.ToolTip.text: banner.folder ? app.plainText("Allow " + banner.folder.name + " for this session") : ""
                }
                QQC2.Button { objectName: "onlyThisFileButton"; visible: banner.folder !== null && banner.folder.allowsOnce; text: "Only this file"; onClicked: banner.decide("once") }
                PrimaryButton { objectName: "allowOnceButton"; visible: banner.folder === null; text: "Allow once"; onClicked: banner.decide("once") }
                QQC2.Button { objectName: "allowForAgentButton"; visible: banner.folder === null; text: "Allow for this agent"; onClicked: banner.decide("session") }
                QQC2.Button {
                    objectName: "alwaysButton"
                    visible: banner.folder === null
                    text: "Always"
                    onClicked: banner.decide("always")
                    Accessible.description: "Adds an allow rule to the policy; needs admin unlock"
                }
                QQC2.Button { objectName: "denyButton"; text: "Deny..."; onClicked: deny.open() }
            }
        }
        // What approving really opens, in full, under the buttons it belongs to.
        QQC2.Label {
            id: warningText
            objectName: "approvalWarning"
            visible: banner.warning !== ""
            Layout.fillWidth: true
            text: banner.warning
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: banner.ink
        }
        QQC2.Label {
            objectName: "approvalFolderNote"
            visible: banner.folder !== null
            Layout.fillWidth: true
            text: banner.folder ? banner.folder.text : ""
            textFormat: Text.PlainText
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            color: banner.ink
        }
    }

    RowLayout {
        visible: banner.kind !== "approval"
        anchors { left: parent.left; right: parent.right; top: parent.top }
        height: banner.rowHeight
        anchors.leftMargin: Kirigami.Units.largeSpacing
        anchors.rightMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        QQC2.BusyIndicator { visible: banner.kind === "preparing"; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
        QQC2.Label {
            textFormat: Text.PlainText
            id: message
            objectName: "bannerMessage"
            Layout.fillWidth: true
            elide: Text.ElideRight
            wrapMode: Text.Wrap // long texts wrap in a narrow window, never cut off
            maximumLineCount: 2
            color: banner.ink
            font.bold: true
            text: {
                switch (banner.kind) {
                case "interrupted": return "This agent was stopped while it was working. A step may be half done."
                case "terminal": return (banner.agent.agent === "codex" ? "Codex" : "Claude Code") + " is asking something. Answer it in the terminal."
                case "plan": return "Plan ready for review"
                case "credentials": return "Credentials unavailable: the agent is paused until credentials can be issued again"
                case "question": return "The agent has a question. Answer it in the terminal."
                case "consent": return banner.agent.unreviewableFiles && banner.agent.unreviewableFiles.length > 0 ? "Some of this project's files cannot be reviewed. Decide before the agent starts." : "This project has settings that run outside the policy. Decide before the agent starts."
                case "failed": return "This agent failed. Retry it or check the terminal output."
                case "preparing": return "Preparing the workspace..."
                case "review": return "Draft pull request is open and waiting for review"
                }
                return ""
            }
            HoverHandler { id: messageHover }
            QQC2.ToolTip.visible: messageHover.hovered && message.truncated
            QQC2.ToolTip.delay: 400
            QQC2.ToolTip.text: app.plainText(message.text)
        }
        QQC2.Label { id: errorText; color: Kirigami.Theme.negativeTextColor; visible: text !== ""; text: banner.errorMessage; elide: Text.ElideRight; Layout.maximumWidth: Kirigami.Units.gridUnit * 14 }

        QQC2.Button { visible: banner.kind === "plan"; text: "View plan"; onClicked: banner.showTab("plan") }
        QQC2.Button { visible: banner.kind === "plan"; text: "Request changes..."; onClicked: changes.open() }
        PrimaryButton {
            visible: banner.kind === "plan"
            text: "Approve plan"
            icon.name: "dialog-ok"
            onClicked: app.call("sessions.approve_plan", { id: banner.agent.id }, function(ok, r, m) { if (!ok) banner.errorMessage = m })
        }
        PrimaryButton {
            objectName: "continueButton"
            visible: banner.kind === "interrupted"
            text: "Continue"
            icon.name: "media-playback-start"
            onClicked: app.continueAgent(banner.agent.id, function(ok, r, m) { if (!ok) banner.errorMessage = m })
        }
        QQC2.Button { visible: banner.kind === "terminal"; text: "Open terminal"; onClicked: banner.showTab("terminal") }
        QQC2.Button { visible: banner.kind === "question"; text: "Open terminal"; onClicked: banner.showTab("terminal") }
        QQC2.Button { visible: banner.kind === "consent"; text: "Review and decide..."; onClicked: consent.open() }
        QQC2.Button { visible: banner.kind === "failed"; text: "Retry"; onClicked: app.call("sessions.retry", { id: banner.agent.id }, function(ok, r, m) { if (!ok) banner.errorMessage = m }) }
        QQC2.Button { visible: banner.kind === "review" && banner.agent.prLinkAllowed === true; text: "Open PR"; onClicked: app.openWebLink(banner.agent.prUrl) }
    }

    // Ask once per agent, as soon as it needs the decision; the banner button reopens it.
    property string askedFor: ""
    function askAboutProject() {
        if (kind !== "consent" || askedFor === String(agent.id)) return
        askedFor = String(agent.id)
        consent.open()
    }
    onKindChanged: askAboutProject()
    onAgentChanged: askAboutProject()
    Component.onCompleted: askAboutProject()
    ProjectConsentDialog { id: consent; agent: banner.agent }
    DenyDialog { id: deny; onDenied: (note) => banner.decide("deny", note) }
    RequestChangesDialog { id: changes; agent: banner.agent }
}
