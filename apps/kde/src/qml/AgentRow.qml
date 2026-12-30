import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// One agent: its state, its name, how long, and one line that says what matters now.
T.ItemDelegate {
    id: row
    required property string agentId
    required property string name
    required property string agent
    required property string host
    required property string branch
    required property string state
    required property string stateLabel
    required property string waitingWords
    required property string failureReason
    required property double sinceAt
    required property bool finishedTurn
    required property bool pinned
    required property string projectColor
    required property string repoPath
    required property string progressLine
    required property int progressDone
    required property int progressTotal
    required property double workingSince
    required property bool circling
    required property var account
    required property int running
    required property var filesSeen
    required property string routine
    /// Every engine has a tab: there is no other one to continue with.
    required property bool allEngines
    signal opened()
    signal teachRequested(string project)
    signal leftRunningRequested()
    signal removeRequested()
    /// "Continue with another engine" from the menu of the row: the agent is opened, and its engines are offered there.
    signal continueRequested()

    readonly property bool local: host === "" || host === "local"
    /// Core switches engines, one is left and the agent has not ended: the menu offers the other engines.
    readonly property bool canContinue: app.engineSwitch.supported && !allEngines && ["preparing", "review", "done"].indexOf(state) < 0
    readonly property string toolName: app.kindByWire[agent] ? app.kindByWire[agent].name : agent
    readonly property string tool: agent === "claude" ? "Claude" : toolName
    readonly property bool reports: app.progress.supported && (state === "running" || (state === "waiting_on_me" && !finishedTurn))
    readonly property bool stepShown: reports && state === "running" && progressLine !== ""
    /// Another computer is said first, so that a long line cannot cut it off.
    readonly property string where: local ? "" : host + " \u00b7 "
    readonly property string now: state === "failed" ? failureReason.split("\n")[0] || stateLabel
        : state === "waiting_on_me" ? waitingWords
        : stateLabel + " \u00b7 " + tool
    readonly property string tone: state === "waiting_on_me" ? (finishedTurn ? "teal" : "attention")
        : state === "failed" ? "bad" : state === "running" || state === "preparing" ? "good" : state === "review" ? "info" : ""
    /// The picked row is darker than the page, so coloured words on it are too.
    function ink(tone) { const c = Look.toneInk(tone); return row.highlighted && !Look.dark ? Qt.darker(c, 1.15) : c }
    /// What the row leaves out: the tool, the computer, the branch, the whole account line and the counts of files.
    readonly property string facts: [
        toolName + " on " + (local ? "this computer" : host),
        branch,
        state === "failed" ? failureReason : "",
        app.account.supported && app.account.revision >= 0 && account.computer !== undefined
            ? app.account.marks(account, app.settings.account_marks || []).map(m => (m.name ? m.name + ": " : "") + m.text).join("\n") : "",
        app.files.supported && filesSeen.read !== undefined ? filesSeen.read + " files read, " + filesSeen.changed + " changed" : ""
    ].filter(t => t !== "").join("\n")
    /// A tooltip guesses markup, and these words are from outside.
    readonly property string tip: app.plainText(facts)
    QQC2.ToolTip.visible: hovered
    QQC2.ToolTip.delay: 700
    QQC2.ToolTip.text: tip

    objectName: "row_" + agentId
    implicitHeight: body.implicitHeight + Look.l
    hoverEnabled: true
    highlighted: app.selectedAgentId === agentId
    onClicked: { forceActiveFocus(); row.opened() }
    Accessible.role: Accessible.Button
    Accessible.name: name + ", " + stateLabel
    Keys.onDeletePressed: if (app.canRemove(agentId)) row.removeRequested()

    background: Rectangle {
        radius: 8
        color: row.highlighted ? Look.pick : row.hovered ? Look.hover : "transparent"
        border.width: row.visualFocus ? 2 : 0
        border.color: Look.focus
    }
    TapHandler {
        acceptedButtons: Qt.RightButton
        enabled: app.projectsSupported || app.templates.supported || app.teach.supported || app.canRemove(row.agentId) || (app.circles.revision >= 0 && app.circles.quiet(row.agentId)) || row.canContinue
        onTapped: rowMenu.popup()
    }
    QQC2.Menu {
        id: rowMenu
        QQC2.MenuItem {
            objectName: "pinAgent"
            visible: app.projectsSupported
            height: visible ? implicitHeight : 0
            text: row.pinned ? "Unpin" : "Pin"
            icon.name: row.pinned ? "window-unpin" : "window-pin"
            onTriggered: app.setPinned(row.agentId, !row.pinned)
        }
        ColourMenu { title: "Project colour"; path: row.repoPath; enabled: app.projectsSupported }
        QQC2.MenuItem {
            objectName: "rowContinueEngine"
            visible: row.canContinue
            height: visible ? implicitHeight : 0
            text: "Continue with another engine"
            icon.name: "media-playback-start"
            onTriggered: row.continueRequested()
        }
        QQC2.MenuItem {
            objectName: "rowWatchCircles"
            visible: app.circles.revision >= 0 && app.circles.quiet(row.agentId)
            height: visible ? implicitHeight : 0
            text: "Watch for circles again"
            onTriggered: app.circles.setQuiet(row.agentId, false)
        }
        QQC2.MenuItem {
            objectName: "rowTeach"
            visible: app.teach.supported && row.repoPath !== "" && row.local
            height: visible ? implicitHeight : 0
            text: "What agents should know"
            onTriggered: row.teachRequested(row.repoPath)
        }
        QQC2.MenuItem {
            objectName: "saveAgentAsTemplate"
            visible: app.templates.supported
            height: visible ? implicitHeight : 0
            text: "Save as template\u2026"
            icon.name: "document-save-as"
            onTriggered: app.templates.fromSession(row.agentId)
        }
        QQC2.MenuItem {
            objectName: "removeFromList"
            visible: app.canRemove(row.agentId)
            height: visible ? implicitHeight : 0
            text: "Remove from list"
            icon.name: "list-remove"
            onTriggered: row.removeRequested()
        }
    }

    contentItem: Item {
        Rectangle {
            objectName: "projectBar_" + row.agentId
            visible: row.projectColor !== ""
            x: 2
            anchors { top: parent.top; bottom: parent.bottom; topMargin: Look.s; bottomMargin: Look.s }
            width: 3
            radius: 1.5
            color: Brand.projectColor(row.projectColor)
        }
        Rectangle {
            objectName: "dot_" + row.agentId
            x: 11
            y: Look.s + (nameLine.height - height) / 2
            width: 8
            height: 8
            radius: 4
            color: Look.toneDot(row.tone)
        }
        ColumnLayout {
            id: body
            anchors { left: parent.left; right: parent.right; top: parent.top; leftMargin: 29; rightMargin: 10; topMargin: Look.s }
            spacing: 2
            RowLayout {
                id: nameLine
                Layout.fillWidth: true
                spacing: Look.s
                Words {
                    text: row.name
                    Layout.fillWidth: true
                    font.weight: row.state === "waiting_on_me" || row.highlighted ? Font.DemiBold : Font.Normal
                }
                Words {
                    objectName: "progressTime_" + row.agentId
                    visible: row.reports && row.state === "running" && text !== ""
                    small: true
                    quiet: true
                    text: app.progress.elapsed(row.workingSince, app.progress.now)
                }
                // How long it has waited for the owner.
                Words {
                    objectName: "rowTime_" + row.agentId
                    visible: (row.state === "waiting_on_me" || row.state === "review") && text !== ""
                    small: true
                    quiet: true
                    text: {
                        const days = row.sinceAt > 0 ? Math.floor((app.progress.now - row.sinceAt) / 86400000) : 0
                        return days > 0 ? days + " d" : app.progress.elapsed(row.sinceAt, app.progress.now)
                    }
                }
            }
            Words {
                objectName: "rowLine_" + row.agentId
                visible: !row.stepShown
                Layout.fillWidth: true
                small: true
                text: row.where + row.now
                color: row.state === "waiting_on_me" || row.state === "failed" ? row.ink(row.tone) : Look.quiet
            }
            Words {
                objectName: "progressLine_" + row.agentId
                visible: row.stepShown
                Layout.fillWidth: true
                small: true
                quiet: true
                text: row.where + row.progressLine
            }
            Words {
                objectName: "runningCount_" + row.agentId
                visible: app.running.supported && row.running > 0
                small: true
                quiet: true
                font.underline: true
                text: row.running === 1 ? "1 server" : row.running + " servers"
                // Its own click: it leads to Left running, not to the agent.
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: row.leftRunningRequested() }
            }
            RowLayout {
                visible: row.routine !== ""
                Layout.fillWidth: true
                spacing: Look.xs
                Glyph { source: "media-playlist-repeat"; size: 12; color: Look.quiet }
                Words {
                    objectName: "rowRoutine_" + row.agentId
                    Layout.fillWidth: true
                    small: true
                    quiet: true
                    text: row.routine
                    Accessible.name: "Routine " + text
                }
            }
            AccountMarks { Layout.fillWidth: true; account: row.account; namedOnly: true; prefix: "rowMark_" + row.agentId + "_" }
            Pill {
                objectName: "circlingChip_" + row.agentId
                visible: app.circles.supported && row.circling
                tone: "attention"
                text: "Seems to go in circles"
            }
            Words {
                objectName: "limitStop_" + row.agentId
                Layout.fillWidth: true
                visible: text !== ""
                wrapMode: Text.Wrap
                small: true
                text: app.limits.revision >= 0 ? app.limits.stopLine(row.agentId, app.limits.now) : ""
            }
            ProgressBar {
                objectName: "progressBar_" + row.agentId
                countName: "progressCount_" + row.agentId
                visible: row.reports && row.progressTotal > 0
                Layout.fillWidth: true
                Layout.topMargin: 2
                done: row.progressDone
                total: row.progressTotal
            }
        }
    }
}
