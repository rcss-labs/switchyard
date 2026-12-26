import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// At most one row, and only when the agent needs something (design 12.1 and 12.4 screen 4).
Rectangle {
    id: banner
    property var agent: ({})

    readonly property string kind: {
        const a = agent
        if (!a || a.state === undefined) return ""
        // Core keeps a reason at an agent that has not failed when it cannot see it; `yard run` takes it back once it sees the agent again.
        // It is shown while the agent waits too: the open question, if any, is on the same row.
        if ((a.state === "running" || a.state === "waiting_on_me") && a.waitingReason !== "interrupted" && a.failureReason) return "blind"
        if (app.directTerminal && a.waitingReason === "interrupted") return "interrupted"
        if (app.directTerminal && a.waitingReason === "terminal") return "terminal"
        if (a.waitingReason === "question") return "question"
        if (a.state === "failed" && !a.failureReason) return "failed" // with a reason, AgentPage shows it in full, with Retry
        if (a.state === "waiting_on_me") return "waiting" // no reason this app knows, such as one stored by an older version
        if (a.state === "preparing") return "preparing"
        if (a.state === "review" && a.prUrl) return "review"
        return ""
    }
    /// What the agent asks: the whole row is then a button that opens the dropdown.
    readonly property var bar: app.question.bar
    readonly property bool asking: !!bar.visible && kind !== "interrupted"
    readonly property bool clickable: asking && app.question.supported
    /// Something that could not be delivered, for an agent that asks nothing any more.
    readonly property string notice: app.question.notice
    readonly property bool finished: asking && !!bar.finished
    readonly property color mark: Brand.askMark(finished)
    readonly property var askColors: Brand.ask(Look.dark, finished)
    visible: kind !== "" || asking || notice !== ""
    // A message row is its text with 10 px above and below, however many lines it takes; an asking row keeps its height.
    readonly property real rowHeight: asking ? Look.size(52) : message.implicitHeight + Look.size(20)
    Layout.preferredHeight: visible ? rowHeight : 0
    implicitHeight: visible ? rowHeight : 0
    property string errorMessage: ""
    // A refused click is about the agent it was made for.
    readonly property string agentId: agent.id || ""
    onAgentIdChanged: errorMessage = ""
    function refused(id) { return function(ok, r, m) { if (!ok && banner.agentId === id) banner.errorMessage = m } }
    // Tinted background with a coloured accent bar. Orange is kept for the one primary button.
    readonly property string tone: kind === "failed" ? "bad" : kind === "review" || kind === "preparing" || kind === "interrupted" ? "info" : "attention"
    readonly property color accent: Look.toneDot(tone)
    color: asking ? (askHover.hovered && clickable && !app.question.open ? Qt.tint(askColors.fill, Qt.alpha(mark, 0.08)) : askColors.fill)
         : Qt.tint(Look.page, Look.toneWash(tone))
    readonly property color ink: asking ? askColors.text : Look.ink
    Rectangle { objectName: "askEdge"; anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Look.xs; color: banner.asking ? banner.mark : banner.accent }
    Rectangle { anchors { left: parent.left; right: parent.right; bottom: parent.bottom } height: 1; color: Look.line; visible: !(banner.asking && app.question.open) }

    QQC2.AbstractButton {
        id: askButton
        objectName: "askBar"
        anchors.fill: parent
        visible: banner.asking
        enabled: banner.clickable
        activeFocusOnTab: true
        leftPadding: Look.xl
        rightPadding: Look.xl
        readonly property string verb: app.question.open ? "Hide" : banner.bar.finished ? "Reply" : "Answer"
        readonly property string title: banner.bar.title || "" // not `text`: "&" there makes an Alt shortcut
        Accessible.name: title + (banner.bar.place ? ", " + banner.bar.place : "") + (banner.clickable ? ". " + verb : "")
        onClicked: app.question.toggle()
        HoverHandler { id: askHover; cursorShape: banner.clickable ? Qt.PointingHandCursor : Qt.ArrowCursor }
        background: Rectangle {
            color: "transparent"
            border.width: askButton.visualFocus ? 2 : 0
            border.color: banner.finished ? banner.askColors.accent : Look.focus
        }
        contentItem: RowLayout {
            spacing: Look.m
            // Drawn here: the theme's question icon keeps its own colour.
            Rectangle {
                objectName: "askMark"
                implicitWidth: Look.size(22)
                implicitHeight: implicitWidth
                radius: width / 2
                color: banner.mark
                Words { objectName: "askQuestionMark"; anchors.centerIn: parent; visible: !banner.finished; text: "?"; textFormat: Text.PlainText; color: Brand.carbon; font.weight: Font.Bold; Accessible.ignored: true }
                Kirigami.Icon { objectName: "askCheck"; anchors.fill: parent; anchors.margins: 3; visible: banner.finished; source: "checkmark"; isMask: true; color: Brand.carbon }
            }
            // A reason Core keeps for an agent that asks: it stays on the row, before the question.
            Words {
                objectName: "askReason"
                visible: banner.kind === "blind"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                text: banner.agent.failureReason || ""
                color: banner.ink
                elide: Text.ElideRight
                maximumLineCount: 1
            }
            Words {
                id: askTitle
                objectName: "askTitle"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                text: askButton.title
                color: banner.ink
                font.pixelSize: Look.size(16)
                font.weight: Font.DemiBold
                elide: Text.ElideRight
                wrapMode: Text.Wrap
                maximumLineCount: 2
                HoverHandler { id: askTitleHover }
                QQC2.ToolTip.visible: askTitleHover.hovered && askTitle.truncated && !app.question.open
                QQC2.ToolTip.delay: 400
                QQC2.ToolTip.text: app.plainText(askTitle.text)
            }
            Words {
                objectName: "askPlace"
                visible: text !== ""
                textFormat: Text.PlainText
                text: banner.bar.place || ""
                color: banner.askColors.quiet
            }
            Words {
                objectName: "askVerb"
                visible: banner.clickable
                textFormat: Text.PlainText
                text: askButton.verb
                color: banner.askColors.accent
                font.weight: Font.DemiBold
            }
            Kirigami.Icon {
                visible: banner.clickable
                source: "arrow-down"
                isMask: true
                color: banner.askColors.accent
                rotation: app.question.open ? 180 : 0
                implicitWidth: Look.size(16)
                implicitHeight: implicitWidth
            }
        }
    }

    RowLayout {
        visible: !banner.asking
        anchors { left: parent.left; right: parent.right; top: parent.top }
        height: banner.rowHeight
        anchors.leftMargin: Look.xl
        anchors.rightMargin: Look.xl
        spacing: Look.m

        QQC2.BusyIndicator { visible: banner.kind === "preparing"; running: visible; implicitWidth: Look.size(22); implicitHeight: implicitWidth }
        Words {
            id: message
            objectName: "bannerMessage"
            Layout.fillWidth: true
            elide: Text.ElideRight
            wrapMode: Text.Wrap // long texts wrap in a narrow window, never cut off
            color: banner.ink
            font.weight: Font.DemiBold
            text: {
                if (banner.notice !== "") return banner.notice
                switch (banner.kind) {
                case "interrupted": return "This agent was stopped while it was working. A step may be half done."
                case "terminal": return (app.kindByWire[banner.agent.agent] ? app.kindByWire[banner.agent.agent].name : banner.agent.agent) + " is asking something. Answer it in the terminal."
                case "blind": return banner.agent.failureReason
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
        Words { objectName: "bannerError"; color: Look.toneInk("bad"); visible: text !== ""; text: banner.errorMessage; Layout.maximumWidth: Look.size(220) }

        PrimaryButton {
            objectName: "continueButton"
            visible: banner.kind === "interrupted"
            implicitHeight: Look.control
            text: "Continue"
            icon.name: "media-playback-start"
            onClicked: { banner.errorMessage = ""; app.continueAgent(banner.agent.id, banner.refused(banner.agent.id)) }
        }
        ActionButton { objectName: "noticeDismiss"; visible: banner.notice !== ""; text: "Dismiss"; onClicked: app.question.dismissNotice() }
        ActionButton { objectName: "bannerRetry"; visible: banner.kind === "failed"; text: "Retry"; onClicked: { banner.errorMessage = ""; app.call("sessions.retry", { id: banner.agent.id }, banner.refused(banner.agent.id)) } }
        ActionButton { visible: banner.kind === "review" && banner.agent.prLinkAllowed === true; text: "Open PR"; onClicked: app.openWebLink(banner.agent.prUrl) }
    }
}
