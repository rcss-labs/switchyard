import QtQuick
import QtQuick.Layouts

/// The top of the sidebar: New agent, the search, and the pages that ask for the owner.
ColumnLayout {
    id: nav
    property string section
    signal newAgentRequested()
    signal inboxRequested()
    signal questionsRequested()
    signal boardsRequested()
    signal planRequested()
    signal routinesRequested()
    function focusSearch() { search.forceActiveFocus() }
    readonly property bool onPage: app.selectedAgentId === "" && app.shells.selected === ""
    spacing: 2

    ActionButton {
        objectName: "newAgentButton"
        Layout.fillWidth: true
        kind: "primary"
        text: "New agent"
        icon.name: "list-add"
        onClicked: nav.newAgentRequested()
        Accessible.description: "Start an agent with no ticket behind it (Ctrl+N)"
    }
    EntryField {
        id: search
        objectName: "agentSearchField"
        Layout.fillWidth: true
        Layout.topMargin: Look.xs
        Layout.bottomMargin: Look.xs
        iconName: "search"
        rightPadding: text === "" ? Look.m : Look.control
        placeholderText: "Search agents"
        Accessible.name: placeholderText
        Component.onCompleted: text = app.agentSearch
        onTextChanged: app.setAgentSearch(text)
        Keys.onEscapePressed: (event) => { if (text !== "") clear(); else event.accepted = false }
        ActionButton {
            objectName: "agentSearchClear"
            visible: search.text !== ""
            anchors { right: parent.right; rightMargin: 3; verticalCenter: parent.verticalCenter }
            kind: "ghost"
            implicitHeight: Look.control - 6
            implicitWidth: implicitHeight
            icon.name: "edit-clear"
            tip: "Clear the search"
            onClicked: { search.clear(); search.forceActiveFocus() }
        }
    }
    NavRow {
        objectName: "inboxNav"
        icon.name: "mail-folder-inbox"
        text: "Inbox"
        count: app.inboxUnseen > 0 ? app.inboxUnseen : ""
        on: nav.section === "inbox" && nav.onPage
        onClicked: nav.inboxRequested()
    }
    NavRow {
        objectName: "boardsRow"
        visible: app.boards.listed
        icon.name: "view-grid"
        text: "Jira boards"
        on: nav.section === "boards" && nav.onPage
        onClicked: nav.boardsRequested()
    }
    NavRow {
        objectName: "questionsRow"
        visible: app.questions.count > 0 || on
        icon.name: "help-contextual"
        text: "Questions"
        count: app.questions.count > 0 ? app.questions.count : ""
        countName: "questionsCount"
        loud: true
        on: nav.section === "questions" && nav.onPage
        onClicked: nav.questionsRequested()
    }
    NavRow {
        objectName: "planRow"
        visible: app.plan.supported
        icon.name: "view-task"
        text: "Plan"
        /// What waits for the owner, as the plan says it.
        count: app.plan.waitCount > 0 ? app.plan.waitCount : ""
        countName: "planWaits"
        loud: true
        on: nav.section === "plan" && nav.onPage
        onClicked: nav.planRequested()
    }
    NavRow {
        objectName: "routinesRow"
        visible: app.routines.supported
        icon.name: "media-playlist-repeat"
        text: "Routines"
        /// What an agent proposed and waits for a yes or a no.
        count: app.routines.proposals > 0 ? app.routines.proposals : ""
        countName: "routineProposals"
        loud: true
        on: nav.section === "routines" && nav.onPage
        onClicked: nav.routinesRequested()
    }
}
