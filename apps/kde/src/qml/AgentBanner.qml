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
    readonly property var askColors: Brand.ask(Kirigami.Theme.backgroundColor.hslLightness < 0.5, finished)
    visible: kind !== "" || asking || notice !== ""
    readonly property real rowHeight: Kirigami.Units.gridUnit * 2.6
    Layout.preferredHeight: visible ? rowHeight : 0
    implicitHeight: visible ? rowHeight : 0
    property string errorMessage: ""
    // Tinted background with a coloured accent bar. Orange is kept for the one primary button.
    readonly property color accent: kind === "failed" ? Kirigami.Theme.negativeTextColor
         : kind === "review" || kind === "preparing" || kind === "interrupted" ? Brand.infoBlue
         : Kirigami.Theme.neutralTextColor
    color: asking ? (askHover.hovered && clickable && !app.question.open ? Qt.tint(askColors.fill, Qt.alpha(mark, 0.08)) : askColors.fill)
         : Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(accent.r, accent.g, accent.b, 0.16))
    readonly property color ink: asking ? askColors.text : Kirigami.Theme.textColor
    Rectangle { objectName: "askEdge"; anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: Kirigami.Units.smallSpacing; color: banner.asking ? banner.mark : banner.accent }
    Kirigami.Separator { anchors { left: parent.left; right: parent.right; bottom: parent.bottom } visible: !(banner.asking && app.question.open) }

    QQC2.AbstractButton {
        id: askButton
        objectName: "askBar"
        anchors.fill: parent
        visible: banner.asking
        enabled: banner.clickable
        activeFocusOnTab: true
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        readonly property string verb: app.question.open ? "Hide" : banner.bar.finished ? "Reply" : "Answer"
        readonly property string title: banner.bar.title || "" // not `text`: "&" there makes an Alt shortcut
        Accessible.name: title + (banner.bar.place ? ", " + banner.bar.place : "") + (banner.clickable ? ". " + verb : "")
        onClicked: app.question.toggle()
        HoverHandler { id: askHover; cursorShape: banner.clickable ? Qt.PointingHandCursor : Qt.ArrowCursor }
        background: Rectangle {
            color: "transparent"
            border.width: askButton.visualFocus ? 2 : 0
            border.color: banner.finished ? banner.askColors.accent : Kirigami.Theme.focusColor
        }
        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing
            // Drawn here: the theme's question icon keeps its own colour.
            Rectangle {
                objectName: "askMark"
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: implicitWidth
                radius: width / 2
                color: banner.mark
                QQC2.Label { objectName: "askQuestionMark"; anchors.centerIn: parent; visible: !banner.finished; text: "?"; textFormat: Text.PlainText; color: Brand.carbon; font.bold: true; Accessible.ignored: true }
                Kirigami.Icon { objectName: "askCheck"; anchors.fill: parent; anchors.margins: 3; visible: banner.finished; source: "checkmark"; isMask: true; color: Brand.carbon }
            }
            QQC2.Label {
                id: askTitle
                objectName: "askTitle"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                text: askButton.title
                color: banner.ink
                font.bold: true
                elide: Text.ElideRight
                wrapMode: Text.Wrap
                maximumLineCount: 2
                HoverHandler { id: askTitleHover }
                QQC2.ToolTip.visible: askTitleHover.hovered && askTitle.truncated && !app.question.open
                QQC2.ToolTip.delay: 400
                QQC2.ToolTip.text: app.plainText(askTitle.text)
            }
            QQC2.Label {
                objectName: "askPlace"
                visible: text !== ""
                textFormat: Text.PlainText
                text: banner.bar.place || ""
                color: banner.askColors.quiet
            }
            QQC2.Label {
                objectName: "askVerb"
                visible: banner.clickable
                textFormat: Text.PlainText
                text: askButton.verb
                color: banner.askColors.accent
                font.bold: true
            }
            Kirigami.Icon {
                visible: banner.clickable
                source: "arrow-down"
                isMask: true
                color: banner.askColors.accent
                rotation: app.question.open ? 180 : 0
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: implicitWidth
            }
        }
    }

    RowLayout {
        visible: !banner.asking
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
                if (banner.notice !== "") return banner.notice
                switch (banner.kind) {
                case "interrupted": return "This agent was stopped while it was working. A step may be half done."
                case "terminal": return (banner.agent.agent === "codex" ? "Codex" : "Claude Code") + " is asking something. Answer it in the terminal."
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
        QQC2.Button { objectName: "noticeDismiss"; visible: banner.notice !== ""; text: "Dismiss"; onClicked: app.question.dismissNotice() }
        QQC2.Button { visible: banner.kind === "failed"; text: "Retry"; onClicked: app.call("sessions.retry", { id: banner.agent.id }, function(ok, r, m) { if (!ok) banner.errorMessage = m }) }
        QQC2.Button { visible: banner.kind === "review" && banner.agent.prLinkAllowed === true; text: "Open PR"; onClicked: app.openWebLink(banner.agent.prUrl) }
    }
}
