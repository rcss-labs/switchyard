import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// The agents in their groups (by state, project or computer), and the menus of the groups.
ListView {
    id: list
    objectName: "agentList"
    signal agentRequested(string id)
    signal teachRequested(string project)
    signal leftRunningRequested()
    signal removeRequested(var ids)

    clip: true
    model: app.agents
    currentIndex: -1
    reuseItems: false
    spacing: 2
    boundsBehavior: Flickable.StopAtBounds
    QQC2.ScrollBar.vertical: ThinBar { id: bar }
    readonly property real rowWidth: width - (bar.visible ? bar.width : 0)
    /// The group that stands first: the button for the grouping is beside it.
    readonly property string firstGroup: app.agents.revision >= 0 && count > 0 ? app.agents.get(0).group || "" : ""

    section.property: "group"
    section.delegate: Item {
        id: header
        // Not a required property: a reused header would keep the section it was made for.
        readonly property var info: app.agents.revision >= 0 ? app.agents.group(section) : ({})
        readonly property bool local: info.kind === "project" && app.teach.revision >= 0 && app.isLocalProject(info.path)
        readonly property int toSay: local ? app.teach.count(info.path) : 0
        width: list.rowWidth
        height: Look.size(32)
        // The Done group: right click offers to remove every finished agent shown. A project: its colour.
        TapHandler {
            acceptedButtons: Qt.RightButton
            enabled: (section === "Done" && app.removeSupported) || (header.info.kind === "project" && (app.projectsSupported || app.teach.supported))
            onTapped: {
                if (header.info.kind !== "project") groupMenu.popup()
                else if (app.teach.supported && header.local) { projectMenu.path = header.info.path; projectMenu.popup() }
                else if (app.projectsSupported) { colourMenu.path = header.info.path; colourMenu.popup() }
            }
        }
        RowLayout {
            anchors { fill: parent; leftMargin: 10; rightMargin: 10; topMargin: Look.xs }
            spacing: Look.s
            Rectangle {
                visible: (header.info.color || "") !== ""
                implicitWidth: 8
                implicitHeight: 8
                radius: 2
                color: Brand.projectColor(header.info.color || "")
            }
            Words {
                objectName: "group_" + header.info.title
                Layout.fillWidth: true
                elide: Text.ElideMiddle
                small: true
                font.weight: Font.DemiBold
                text: header.info.title || ""
                // A group of nothing but finished turns has their teal.
                color: section === "Waiting on me" && app.waitingCount === 0 ? Brand.tealInk(Look.dark)
                     : section === "Failed" ? Look.toneInk("bad") : Look.quiet
            }
            // What the owner keeps saying to this project's agents.
            ActionButton {
                objectName: "teachCount_" + header.info.title
                visible: header.toSay > 0
                kind: "ghost"
                implicitHeight: Look.size(24)
                icon.name: "documentinfo"
                text: header.toSay
                tip: "What agents should know"
                Accessible.name: "What agents should know: " + header.toSay
                onClicked: list.teachRequested(header.info.path)
            }
            Words { small: true; quiet: true; text: header.info.count || 0 }
            ActionButton {
                id: groupButton
                objectName: "groupByButton"
                visible: section === list.firstGroup
                kind: "ghost"
                implicitHeight: Look.size(24)
                implicitWidth: implicitHeight
                icon.name: "view-group"
                readonly property string by: ({ state: "State", project: "Project", computer: "Computer" })[app.groupBy] || ""
                tip: "Group agents by: " + by
                onClicked: groupByMenu.popup(groupButton, 0, height)
            }
        }
    }

    // Outside the headers, which come and go with their groups.
    QQC2.Menu {
        id: groupByMenu
        QQC2.MenuItem { enabled: false; text: "Group agents by" }
        Repeater {
            model: [["state", "State"], ["project", "Project"], ["computer", "Computer"]]
            delegate: QQC2.MenuItem {
                required property var modelData
                objectName: "groupBy_" + modelData[0]
                text: modelData[1]
                checkable: true
                checked: app.groupBy === modelData[0]
                onTriggered: app.groupBy = modelData[0]
            }
        }
    }
    ColourMenu { id: colourMenu; title: "Colour" }
    QQC2.Menu {
        id: projectMenu
        property string path: ""
        QQC2.MenuItem {
            objectName: "projectTeach"
            text: "What agents should know"
            onTriggered: list.teachRequested(projectMenu.path)
        }
        ColourMenu { title: "Colour"; path: projectMenu.path; enabled: app.projectsSupported }
    }
    QQC2.Menu {
        id: groupMenu
        QQC2.MenuItem {
            objectName: "removeAllFinished"
            text: "Remove all finished"
            icon.name: "list-remove"
            enabled: app.finishedAgentIds().length > 0
            onTriggered: list.removeRequested(app.finishedAgentIds())
        }
    }

    delegate: AgentRow {
        width: list.rowWidth
        onOpened: list.agentRequested(agentId)
        onTeachRequested: (project) => list.teachRequested(project)
        onLeftRunningRequested: list.leftRunningRequested()
        onRemoveRequested: list.removeRequested([agentId])
        onContinueRequested: { list.agentRequested(agentId); app.askEngine(agentId) }
    }

    EmptyNote {
        anchors.centerIn: parent
        width: parent.width - Look.l * 2
        visible: list.count === 0
        title: app.agentCount === 0 ? "No agents yet" : "No matching agents"
        text: app.agentCount === 0 ? "Choose New agent, or send an inbox item to an agent." : "Nothing matches the search."
    }
}
