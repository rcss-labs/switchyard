import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Header row: title, source, agent, host, state, and the agent's actions.
RowLayout {
    id: header
    property var agent: ({})
    signal linkRequested()
    // A narrow window (960 px) keeps the name, the state and the actions; the chips for agent and host go to Info.
    readonly property bool compact: width < Kirigami.Units.gridUnit * 56
    // The state's words can be long ("Wants to run a command"); the chips for agent and host then make way sooner.
    readonly property bool crowded: width < Kirigami.Units.gridUnit * 56 + Math.max(0, stateChip.implicitWidth - Kirigami.Units.gridUnit * 4)
    readonly property int buttonDisplay: compact ? QQC2.AbstractButton.IconOnly : QQC2.AbstractButton.TextBesideIcon
    spacing: Kirigami.Units.smallSpacing
    Layout.margins: Kirigami.Units.smallSpacing
    implicitHeight: Kirigami.Units.gridUnit * 2.4

    Item { implicitWidth: Kirigami.Units.smallSpacing }
    Kirigami.Heading {
        textFormat: Text.PlainText
        level: 3
        text: header.agent.name || ""
        elide: Text.ElideRight
        Layout.fillWidth: true
        Layout.minimumWidth: Kirigami.Units.gridUnit * 6
        Layout.maximumWidth: Kirigami.Units.gridUnit * 28
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        objectName: "headerSourceLink"
        visible: !!header.agent.sourceLinkLabel
        text: app.plainText(header.agent.sourceLinkLabel || "")
        icon.name: "internet-services"
        onClicked: app.openWebLink(header.agent.sourceUrl)
    }
    QQC2.Label { visible: !header.agent.sourceItemId && !header.crowded; text: "Manual"; opacity: 0.7 }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        visible: !header.agent.sourceItemId
        text: "Link to ticket..."
        icon.name: "insert-link"
        onClicked: header.linkRequested()
    }
    Chip { visible: !header.crowded; text: header.agent.agent === "codex" ? "Codex" : "Claude Code"; iconName: "utilities-terminal" }
    Chip { visible: !header.crowded; text: header.agent.host || "local"; iconName: "network-server" }
    StateChip { id: stateChip; objectName: "headerChip"; Layout.minimumWidth: Math.min(implicitWidth, Kirigami.Units.gridUnit * 6); Layout.maximumWidth: implicitWidth; state: header.agent.state || ""; finishedTurn: header.agent.finishedTurn === true; label: header.agent.waitingShortWords || header.agent.stateLabel || "" }
    Item { Layout.fillWidth: true; Layout.minimumWidth: 0 }

    QQC2.ToolButton {
        display: header.buttonDisplay
        objectName: "openFolderButton"
        visible: !!header.agent.id
        enabled: header.agent.folderEnabled === true
        text: app.plainText(header.agent.folderLabel || "Open folder")
        icon.name: "folder-open"
        QQC2.ToolTip.visible: hovered && (!enabled || header.compact)
        QQC2.ToolTip.text: enabled ? text : app.plainText(header.agent.folderReason || "")
        Accessible.description: header.agent.folderReason || ""
        onClicked: app.openFolder(header.agent.id)
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        objectName: "headerPrLink"
        visible: header.agent.prLinkAllowed === true
        text: "Open PR"
        icon.name: "vcs-merge-request"
        onClicked: app.openWebLink(header.agent.prUrl)
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        visible: header.agent.state === "failed" && !header.agent.failureReason
        text: "Retry"
        icon.name: "view-refresh"
        onClicked: app.call("sessions.retry", { id: header.agent.id })
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        objectName: "graduateButton"
        QQC2.ToolTip.visible: hovered && header.compact
        QQC2.ToolTip.text: text
        visible: header.agent.isScratch === true && header.agent.state !== "done"
        text: "Graduate to repo..."
        icon.name: "folder-new"
        onClicked: graduate.open()
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        visible: header.agent.isScratch === true
        text: "Finish & discard"
        icon.name: "edit-delete"
        onClicked: discard.open()
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        visible: header.agent.isScratch === false && header.agent.state !== "done"
        text: "Finish..."
        icon.name: "dialog-ok-apply"
        onClicked: finish.open()
    }
    QQC2.ToolButton {
        display: header.buttonDisplay
        QQC2.ToolTip.visible: hovered && header.compact && text !== ""
        QQC2.ToolTip.text: text
        objectName: "removeFromListButton"
        visible: !!header.agent.id && app.canRemove(header.agent.id)
        text: "Remove from list"
        icon.name: "list-remove"
        onClicked: remove.ask([header.agent.id])
    }
    Item { implicitWidth: Kirigami.Units.smallSpacing }

    RemoveDialog { id: remove }
    /// "Finish" of the jump field: what the header's own button does.
    function finishAgent() { if (agent.isScratch) discard.open(); else finish.open() }
    GraduateDialog { id: graduate; agent: header.agent }
    DiscardDialog { id: discard; agent: header.agent }
    FinishDialog { id: finish; agent: header.agent }
}
