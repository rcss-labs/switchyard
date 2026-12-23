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
        if (app.directTerminal && a.waitingReason === "interrupted") return "interrupted"
        if (app.directTerminal && a.waitingReason === "terminal") return "terminal"
        if (a.waitingReason === "credentials_unavailable") return "credentials"
        if (a.waitingReason === "question") return "question"
        if (a.state === "failed" && !a.failureReason) return "failed" // with a reason, AgentPage shows it in full, with Retry
        if (a.state === "waiting_on_me") return "waiting" // no reason this app knows, such as one stored by an older version
        if (a.state === "preparing") return "preparing"
        if (a.state === "review" && a.prUrl) return "review"
        return ""
    }
    visible: kind !== ""
    readonly property real rowHeight: Kirigami.Units.gridUnit * 2.6
    Layout.preferredHeight: visible ? rowHeight : 0
    implicitHeight: visible ? rowHeight : 0
    property string errorMessage: ""
    // Tinted background with a coloured accent bar. Orange is kept for the one primary button.
    readonly property color accent: kind === "failed" || kind === "credentials" ? Kirigami.Theme.negativeTextColor
         : kind === "review" || kind === "preparing" || kind === "interrupted" ? Brand.infoBlue
         : Kirigami.Theme.neutralTextColor
    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(accent.r, accent.g, accent.b, 0.16))
    readonly property color ink: Kirigami.Theme.textColor
    Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Kirigami.Units.smallSpacing; color: banner.accent }
    Kirigami.Separator { anchors { left: parent.left; right: parent.right; bottom: parent.bottom } }

    RowLayout {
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
                case "credentials": return "Credentials unavailable: the agent is paused until credentials can be issued again"
                case "question": return "The agent has a question. Answer it in the terminal."
                case "failed": return "This agent failed. Retry it or check the terminal output."
                case "waiting": return "This agent is waiting for you. Answer it in the terminal."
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

        PrimaryButton {
            objectName: "continueButton"
            visible: banner.kind === "interrupted"
            text: "Continue"
            icon.name: "media-playback-start"
            onClicked: app.continueAgent(banner.agent.id, function(ok, r, m) { if (!ok) banner.errorMessage = m })
        }
        QQC2.Button { visible: banner.kind === "terminal"; text: "Open terminal"; onClicked: banner.showTab("terminal") }
        QQC2.Button { objectName: "openTerminalButton"; visible: banner.kind === "question" || banner.kind === "waiting"; text: "Open terminal"; onClicked: banner.showTab("terminal") }
        QQC2.Button { visible: banner.kind === "failed"; text: "Retry"; onClicked: app.call("sessions.retry", { id: banner.agent.id }, function(ok, r, m) { if (!ok) banner.errorMessage = m }) }
        QQC2.Button { visible: banner.kind === "review" && banner.agent.prLinkAllowed === true; text: "Open PR"; onClicked: app.openWebLink(banner.agent.prUrl) }
    }
}
