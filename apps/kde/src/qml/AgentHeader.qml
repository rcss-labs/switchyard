import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// The name and its state, one line of context, and what can be done. What is not an obvious next step is in "...".
/// Buttons lose their words when the page is too narrow for them; nothing runs off the edge.
Item {
    id: header
    objectName: "agentHeader"
    property var agent: ({})
    signal linkRequested()
    signal retryRequested()
    /// The owner chose another engine for the agent, from the menu.
    signal continueAsked(string engine, string name)
    implicitHeight: Look.header

    readonly property bool present: !!agent.id
    readonly property bool scratch: agent.isScratch === true
    readonly property bool done: agent.state === "done"
    readonly property bool canRemove: present && app.canRemove(agent.id)
    readonly property bool showPr: agent.prLinkAllowed === true
    readonly property bool showRetry: agent.state === "failed" && !agent.failureReason
    readonly property bool showGraduate: scratch && !done
    readonly property bool showFinish: agent.isScratch === false && !done
    readonly property bool showRemove: canRemove && done
    readonly property bool menuLink: present && !agent.sourceItemId
    readonly property bool menuTemplate: present && app.templates.supported
    readonly property bool menuRemove: canRemove && !done
    // Engines with a tab, as the tab bar of the page has them; the working one is a tab even with no other engine.
    readonly property var tabAgents: (agent.engines && agent.engines.length ? agent.engines : [{ agent: agent.agent || "" }])
    readonly property bool everyEngineHasTab: ["claude", "codex", "opencode"].every(engine => tabAgents.some(tab => tab.agent === engine))
    readonly property bool menuContinue: present && app.engineSwitch.supported && ["preparing", "review", "done"].indexOf(agent.state) < 0 && !everyEngineHasTab
    readonly property bool showMore: menuLink || menuTemplate || menuRemove || menuContinue

    readonly property string folderText: app.plainText(agent.folderLabel || "Open folder")

    FontMetrics { id: metrics; font.pixelSize: Look.text; font.weight: Font.Medium }
    function labelled(text) { return Math.ceil(metrics.advanceWidth(text)) + Look.size(28) + 24 }
    /// The width of the buttons with words: all of them, or only the one that is the next step.
    function buttonsWidth(all) {
        const buttons = [[showPr, "Open PR"], [present, folderText], [showRetry, "Retry", true], [showGraduate, "Graduate to repo..."],
                         [scratch, "Finish & discard"], [showFinish, "Finish...", true], [showRemove, "Remove from list", true]]
        let width = showMore ? Look.control + Look.s : 0
        for (const [there, text, next] of buttons)
            if (there) width += (all || next ? labelled(text) : Look.control) + Look.s
        return width
    }
    /// What the name and the line under it keep before the buttons give way.
    readonly property real textRoom: Look.size(320)
    readonly property real room: width - Look.xl - Look.l - Look.l - textRoom
    /// 0: words on every button. 1: only on the next step. 2: icons.
    readonly property int tight: buttonsWidth(true) <= room ? 0 : buttonsWidth(false) <= room ? 1 : 2

    component Action: ActionButton {
        property string label
        /// The obvious next step keeps its words longest.
        property bool next: false
        readonly property bool short_: header.tight > (next ? 1 : 0)
        text: short_ ? "" : label
        tip: short_ ? label : ""
        Accessible.name: label
    }
    component Dot: Words { quiet: true; text: "\u00b7"; font.pixelSize: Look.size(13) }
    // Fills up to its own width: an item that does not fill is never made narrower by a layout.
    component Fact: Words { quiet: true; font.pixelSize: Look.size(13); elide: Text.ElideRight; Layout.fillWidth: true; Layout.minimumWidth: 0; Layout.maximumWidth: implicitWidth + 1 }

    RowLayout {
        anchors { fill: parent; leftMargin: Look.xl; rightMargin: Look.l }
        spacing: Look.s
        ColumnLayout {
            id: lines
            /// Too little room for the whole second line: the tool (also in the sidebar) and "This computer" go.
            readonly property bool brief: ticket.implicitWidth + (source.visible ? source.implicitWidth : 0) + tool.implicitWidth
                + computer.implicitWidth + Math.min(place.implicitWidth, Look.size(200)) + Look.size(64) > width
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.rightMargin: Look.s
            spacing: Look.xs
            RowLayout {
                spacing: Look.m
                Words {
                    objectName: "headerName"
                    text: header.agent.name || ""
                    font.pixelSize: Look.size(18)
                    font.weight: Font.DemiBold
                    Layout.fillWidth: true
                    Layout.maximumWidth: implicitWidth + 1
                    Layout.minimumWidth: 0
                    Accessible.role: Accessible.Heading
                    HoverHandler { id: nameHover }
                    QQC2.ToolTip.visible: nameHover.hovered && truncated
                    QQC2.ToolTip.text: app.plainText(text)
                }
                Pill {
                    objectName: "headerChip"
                    property string label: header.agent.waitingShortWords || header.agent.stateLabel || ""
                    readonly property color mark: Look.toneDot(tone)
                    visible: label !== ""
                    text: label
                    dotted: true
                    tone: header.agent.state === "waiting_on_me" ? (header.agent.finishedTurn === true ? "teal" : "attention")
                        : header.agent.state === "failed" ? "bad"
                        : header.agent.state === "running" ? "good"
                        : header.agent.state === "review" || header.agent.state === "preparing" ? "info" : ""
                }
                Pill {
                    objectName: "headerRoutine"
                    visible: !!header.agent.routine
                    text: header.agent.routine || ""
                    tone: "info"
                    Accessible.name: "Started by the routine " + text
                }
                Item { Layout.fillWidth: true }
            }
            RowLayout {
                spacing: Look.s
                Fact { id: ticket; objectName: "headerTicket"; Layout.minimumWidth: Math.min(implicitWidth, Look.size(120)); text: header.agent.sourceItemId ? header.agent.sourceExternalId || "" : "Manual"; visible: text !== "" }
                T.AbstractButton {
                    id: source
                    objectName: "headerSourceLink"
                    visible: !!header.agent.sourceLinkLabel
                    text: app.plainText(header.agent.sourceLinkLabel || "")
                    implicitWidth: sourceWords.implicitWidth
                    implicitHeight: sourceWords.implicitHeight
                    Layout.minimumWidth: 0
                    hoverEnabled: true
                    focusPolicy: Qt.StrongFocus
                    Accessible.role: Accessible.Link
                    Accessible.name: text
                    onClicked: app.openWebLink(header.agent.sourceUrl)
                    contentItem: Words { id: sourceWords; text: source.text; color: Look.focus; font.pixelSize: Look.size(13); font.underline: source.hovered || source.visualFocus }
                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                }
                Dot { visible: tool.visible }
                Fact { id: tool; objectName: "headerTool"; visible: !lines.brief; Layout.minimumWidth: implicitWidth; text: app.kindByWire[header.agent.agent] ? app.kindByWire[header.agent.agent].name : header.agent.agent || "" }
                Dot { visible: computer.visible }
                Fact {
                    id: computer
                    readonly property bool here: !header.agent.host || header.agent.host === "local"
                    visible: !here || !lines.brief
                    Layout.minimumWidth: Math.min(implicitWidth, Look.size(96))
                    text: here ? "This computer" : header.agent.host
                }
                Dot {}
                Fact {
                    id: place
                    objectName: "headerPlace"
                    function last(path) { return String(path || "").replace(/\/+$/, "").split("/").pop() }
                    Layout.fillWidth: true
                    // Never squeezed to nothing: that would leave the dot before it pointing at an empty place.
                    Layout.minimumWidth: Math.min(implicitWidth, Look.size(64))
                    text: header.agent.branch ? (header.agent.repoPath ? last(header.agent.repoPath) + " / " : "") + header.agent.branch
                        : header.scratch ? "Scratch folder" : last(header.agent.path)
                    elide: Text.ElideMiddle
                }
                Item { Layout.fillWidth: true }
            }
        }

        Action {
            objectName: "headerPrLink"
            visible: header.showPr
            label: "Open PR"
            icon.name: "vcs-merge-request"
            onClicked: app.openWebLink(header.agent.prUrl)
        }
        // A button that is off gets no hover: the item around it says why.
        Item {
            visible: header.present
            implicitWidth: folder.implicitWidth
            implicitHeight: folder.implicitHeight
            HoverHandler { id: why }
            QQC2.ToolTip.visible: why.hovered && !folder.enabled && !!header.agent.folderReason
            QQC2.ToolTip.text: app.plainText(header.agent.folderReason || "")
            Action {
                id: folder
                objectName: "openFolderButton"
                anchors.fill: parent
                enabled: header.agent.folderEnabled === true
                label: header.folderText
                icon.name: "folder-open"
                Accessible.description: header.agent.folderReason || ""
                onClicked: app.openFolder(header.agent.id)
            }
        }
        Action {
            objectName: "headerRetry"
            visible: header.showRetry
            next: true
            label: "Retry"
            icon.name: "view-refresh"
            onClicked: header.retryRequested()
        }
        Action {
            objectName: "graduateButton"
            visible: header.showGraduate
            label: "Graduate to repo..."
            icon.name: "folder-new"
            onClicked: graduate.open()
        }
        Action {
            objectName: "headerDiscard"
            visible: header.scratch
            label: "Finish & discard"
            icon.name: "edit-delete"
            onClicked: discard.open()
        }
        Action {
            objectName: "headerFinish"
            visible: header.showFinish
            next: true
            label: "Finish..."
            icon.name: "dialog-ok-apply"
            onClicked: finish.open()
        }
        Action {
            objectName: "removeFromListButton"
            visible: header.showRemove
            next: true
            label: "Remove from list"
            icon.name: "list-remove"
            onClicked: remove.ask([header.agent.id])
        }
        ActionButton {
            id: more
            objectName: "headerMore"
            visible: header.showMore
            kind: "ghost"
            icon.name: "overflow-menu"
            tip: "More actions"
            onClicked: menu.popup(more, more.width - menu.width, more.height + Look.xs)
            QQC2.Menu {
                id: menu
                QQC2.MenuItem {
                    objectName: "headerLinkTicket"
                    visible: header.menuLink
                    height: visible ? implicitHeight : 0
                    text: "Link to ticket..."
                    icon.name: "insert-link"
                    onTriggered: header.linkRequested()
                }
                QQC2.MenuItem {
                    objectName: "headerContinueEngine"
                    visible: header.menuContinue
                    height: visible ? implicitHeight : 0
                    text: "Continue with another engine"
                    icon.name: "media-playback-start"
                    onTriggered: picker.ask()
                }
                QQC2.MenuItem {
                    objectName: "headerSaveTemplate"
                    visible: header.menuTemplate
                    height: visible ? implicitHeight : 0
                    text: "Save as template\u2026"
                    icon.name: "document-save-as"
                    onTriggered: app.templates.fromSession(header.agent.id)
                }
                QQC2.MenuItem {
                    objectName: "headerRemoveMenu"
                    visible: header.menuRemove
                    height: visible ? implicitHeight : 0
                    text: "Remove from list"
                    icon.name: "list-remove"
                    onTriggered: remove.ask([header.agent.id])
                }
            }
        }
    }

    EnginePicker {
        id: picker
        agentId: header.agent.id || ""
        tabs: header.tabAgents
        anchorItem: more
        onContinueAsked: (engine, name) => header.continueAsked(engine, name)
    }
    RemoveDialog { id: remove }
    /// "Continue with another engine": the engines are offered at the menu's place (also for an agent just opened).
    function askEngines() { picker.ask() }
    /// "Finish" of the jump field: what the header's own button does.
    function finishAgent() { if (agent.isScratch) discard.open(); else finish.open() }
    // Each keeps the agent it was opened for: the page can turn under an open dialog (a place from the desktop's search).
    GraduateDialog { id: graduate }
    DiscardDialog { id: discard }
    FinishDialog { id: finish }
    Binding { target: graduate; property: "agent"; value: header.agent; when: !graduate.visible; restoreMode: Binding.RestoreNone }
    Binding { target: discard; property: "agent"; value: header.agent; when: !discard.visible; restoreMode: Binding.RestoreNone }
    Binding { target: finish; property: "agent"; value: header.agent; when: !finish.visible; restoreMode: Binding.RestoreNone }
}
