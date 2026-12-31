import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

/// Jira boards: the chosen boards as Jira has them, their tickets to move between columns, and in front of them
/// "Send to Agent" (docs/api.md, "Jira boards").
/// All texts of tickets come from Jira: plain.
Rectangle {
    id: page
    objectName: "boardsPage"
    color: Look.page
    readonly property var boards: app.boards
    readonly property var board: boards.board
    signal openAgent(string id)
    Accessible.name: "Jira boards"
    /// In a small window the header has narrower choices, and leaves out the sprint and when the board was read.
    readonly property bool roomy: width >= Look.size(900)

    function reveal(item) {
        const left = item.mapToItem(sideways.contentItem, 0, 0).x
        if (left < sideways.contentX) sideways.contentX = left
        else if (left + item.width > sideways.contentX + sideways.width) sideways.contentX = left + item.width - sideways.width
    }
    function openMenu(card) {
        ticketMenu.ticketKey = card.ticketKey
        ticketMenu.url = card.url
        ticketMenu.moving = !!card.row.moving
        ticketMenu.targets = boards.moveTargets(card.ticketKey)
        // "Move to" is there only while there is somewhere to go.
        const has = ticketMenu.menuAt(1) === moveMenu
        if (ticketMenu.targets.length > 0 && !has) ticketMenu.insertMenu(1, moveMenu)
        else if (ticketMenu.targets.length === 0 && has) ticketMenu.takeMenu(1)
        ticketMenu.popup(card, Look.l, Look.l)
    }
    QQC2.Menu {
        id: ticketMenu
        property string ticketKey
        property string url
        property bool moving
        property var targets: []
        QQC2.MenuItem { objectName: "boardMenuSend"; text: "Send to Agent"; enabled: !ticketMenu.moving; onTriggered: page.boards.send(ticketMenu.ticketKey) }
        QQC2.MenuItem { objectName: "boardMenuOpen"; text: "Open in Jira"; onTriggered: app.openWebLink(ticketMenu.url) }
    }

    QQC2.Menu {
        id: moveMenu
        title: "Move to"
        Instantiator {
            model: ticketMenu.targets
            delegate: QQC2.MenuItem {
                required property var modelData
                objectName: "boardMoveTo_" + (modelData.column + 1)
                text: app.plainText(modelData.name).replace(/&/g, "&&")
                Accessible.name: "Move to " + modelData.name
                onTriggered: page.boards.move(ticketMenu.ticketKey, modelData.column)
            }
            onObjectAdded: (index, item) => moveMenu.insertItem(index, item)
            onObjectRemoved: (index, item) => moveMenu.removeItem(item)
        }
    }

    component Card: T.ItemDelegate {
        id: card
        required property var row
        required property string key
        required property int index
        readonly property string ticketKey: key
        readonly property string url: row.url
        objectName: "boardCard_" + key
        width: ListView.view ? ListView.view.width : 0
        implicitHeight: contentItem.implicitHeight + Look.s * 2
        padding: Look.s
        hoverEnabled: true
        activeFocusOnTab: true
        opacity: row.moving ? 0.55 : 1
        Accessible.role: Accessible.Button
        Accessible.name: [key, row.title, row.type_label, row.priority, row.assignee, row.session_id ? "has an agent" : "", row.moving ? "moving" : ""].filter(t => !!t).join(", ")
        onClicked: app.openWebLink(url)
        // Tab may reach a card that is scrolled away, in its column or beside the window.
        onActiveFocusChanged: if (activeFocus && ListView.view) { ListView.view.positionViewAtIndex(index, ListView.Contain); page.reveal(card) }
        Keys.onReturnPressed: clicked()
        Keys.onEnterPressed: clicked()
        Keys.onMenuPressed: page.openMenu(card)
        Keys.onPressed: (event) => {
            if (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier)) { page.openMenu(card); event.accepted = true }
        }
        background: Rectangle {
            radius: Look.radius
            color: card.hovered ? Look.hover : Look.card
            border.width: card.visualFocus ? 2 : 1
            border.color: card.visualFocus ? Look.focus : Look.edge
        }
        TapHandler { acceptedButtons: Qt.RightButton; onTapped: page.openMenu(card) }
        // Dragged onto "Send to Agent". The list must not take the drag for a scroll.
        DragHandler {
            id: drag
            enabled: !card.row.moving
            target: null
            grabPermissions: PointerHandler.CanTakeOverFromAnything
            property bool taken: false
            function follow() {
                handle.x = centroid.position.x
                handle.y = centroid.position.y
            }
            onCentroidChanged: if (active) follow()
            // Let go, or the pointer taken away: Qt says which only after the handler stopped, so the drop waits for it.
            onActiveChanged: {
                if (!active) { Qt.callLater(card.letGo); return }
                taken = false
                follow()
                handle.Drag.start()
            }
            onCanceled: taken = true
        }
        function letGo() {
            if (drag.taken) handle.Drag.cancel()
            else handle.Drag.drop()
        }
        Item {
            id: handle
            readonly property string ticketKey: card.key
            Drag.keys: ["switchyard-board-ticket"]
            Drag.source: handle
        }
        contentItem: ColumnLayout {
            spacing: Look.xs
            RowLayout {
                spacing: Look.s
                Words { text: card.key; small: true; quiet: true; Layout.fillWidth: true }
                QQC2.BusyIndicator {
                    objectName: "boardMoving_" + card.key
                    visible: !!card.row.moving
                    running: visible
                    implicitWidth: Look.size(16)
                    implicitHeight: Look.size(16)
                    padding: 0
                }
                ActionButton {
                    objectName: "boardAgent_" + card.key
                    visible: !!card.row.session_id
                    kind: "link"
                    text: "\u25cf agent"
                    implicitHeight: Look.size(20)
                    Accessible.name: "Open the agent of " + card.key
                    onClicked: page.openAgent(card.row.session_id)
                    // Else Enter goes on to the card, which opens Jira.
                    Keys.onReturnPressed: clicked()
                    Keys.onEnterPressed: clicked()
                }
            }
            Words { objectName: "boardTitle_" + card.key; text: card.row.title; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Words {
                visible: text !== ""
                text: [card.row.type_label, card.row.priority, card.row.assignee].filter(t => !!t).join(" \u00b7 ")
                small: true
                quiet: true
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
        }
    }

    component Send: Rectangle {
        id: send
        required property var row
        required property string key
        readonly property bool failed: row.state === "failed"
        readonly property bool needsYou: row.state === "needs_you"
        objectName: "boardSend_" + key
        width: ListView.view ? ListView.view.width : 0
        implicitHeight: lines.implicitHeight + Look.s * 2
        radius: Look.radius
        color: Look.card
        border.color: Look.edge
        Accessible.role: Accessible.Grouping
        Accessible.name: key + ", " + row.title + ", " + reason.text
        ColumnLayout {
            id: lines
            anchors { left: parent.left; right: parent.right; top: parent.top; margins: Look.s }
            spacing: Look.xs
            Words { text: send.key; small: true; quiet: true }
            Words { text: send.row.title || ""; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Words {
                id: reason
                objectName: "boardReason_" + send.key
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                small: true
                color: Look.toneInk(send.failed ? "bad" : send.needsYou ? "attention" : "")
                text: send.row.problem ? send.row.problem
                    : send.needsYou ? "Which repository is it for?"
                    : send.row.step === "move" ? "Moving to In Progress\u2026"
                    : send.row.step === "start" ? "Starting the agent\u2026" : "Sending\u2026"
                Accessible.role: send.failed ? Accessible.AlertMessage : Accessible.StaticText
                Accessible.name: text
            }
            Flow {
                Layout.fillWidth: true
                spacing: Look.xs
                ActionButton {
                    objectName: "boardChooseRepo_" + send.key
                    visible: send.needsYou
                    kind: "primary"
                    text: "Choose repository"
                    Accessible.name: "Choose the repository of " + send.key
                    onClicked: repoDialog.ask(send.key, send.row.suggestion)
                }
                ActionButton {
                    objectName: "boardSetting_" + send.key
                    visible: send.row.needsSetting === true
                    text: "Choose the status"
                    Accessible.name: "Choose what In Progress means for this board"
                    onClicked: app.showConnector("jira")
                }
                ActionButton {
                    objectName: "boardRetry_" + send.key
                    visible: send.failed
                    text: "Retry"
                    Accessible.name: "Retry " + send.key
                    onClicked: page.boards.retry(send.key)
                }
                ActionButton {
                    objectName: "boardRemove_" + send.key
                    visible: send.failed || send.needsYou
                    kind: "ghost"
                    text: "Remove"
                    Accessible.name: "Remove " + send.key + " from Send to Agent"
                    onClicked: page.boards.remove(send.key)
                }
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            title: "Jira boards"
            Dropdown {
                id: picker
                objectName: "boardPicker"
                // Narrower in a small window, so that the header holds all it has.
                Layout.preferredWidth: Look.size(page.roomy ? 220 : 170)
                Layout.minimumWidth: Look.size(120)
                model: page.boards.names
                currentIndex: page.boards.index
                Accessible.name: "Board"
                onActivated: (index) => page.boards.choose(index)
                onModelChanged: currentIndex = Qt.binding(() => page.boards.index)
            }
            Words { text: "Assignee"; quiet: true }
            // The count stands under the control: beside it, it would take the room of the title.
            ColumnLayout {
                spacing: 2
                Layout.preferredWidth: Look.size(page.roomy ? 180 : 150)
                Layout.minimumWidth: Look.size(120)
                Layout.maximumWidth: Look.size(180)
                Dropdown {
                    id: assignee
                    objectName: "boardAssignee"
                    // An open menu stays as it was offered, whatever a reading brings meanwhile.
                    property var offered: []
                    Binding on offered { when: !assignee.popup.visible; value: page.boards.assignees; restoreMode: Binding.RestoreNone }
                    Layout.fillWidth: true
                    model: offered
                    textRole: "name"
                    function follow() { currentIndex = Qt.binding(() => offered.findIndex(entry => entry.key === page.boards.assignee)) }
                    Component.onCompleted: follow()
                    onModelChanged: follow()
                    onActivated: (index) => { page.boards.chooseAssignee(offered[index]); follow() }
                    Accessible.name: "Assignee: " + displayText
                }
                Words { objectName: "boardAssigneeShown"; visible: text !== ""; text: page.boards.shownTickets; quiet: true; small: true; Layout.fillWidth: true }
            }
            Words { objectName: "boardsSprint"; visible: text !== "" && page.roomy; text: page.board.sprint }
            Words { objectName: "boardsRead"; visible: text !== "" && page.roomy; text: page.boards.readAgo; quiet: true }
            ActionButton { objectName: "boardsRefresh"; text: "Refresh"; icon.name: "view-refresh"; onClicked: page.boards.refresh() }
        }
        Kirigami.InlineMessage {
            objectName: "boardsProblem"
            Layout.fillWidth: true
            Layout.margins: visible ? Look.s : 0
            readonly property string wrong: page.boards.error || page.boards.readError
            visible: page.board.problem !== "" || wrong !== ""
            type: wrong !== "" ? Kirigami.MessageType.Error : Kirigami.MessageType.Warning
            text: app.plainText(wrong || page.board.problem)
        }
        Words {
            objectName: "boardsReading"
            visible: !page.board.read && page.board.problem === "" && page.boards.readError === ""
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.topMargin: Look.s
            quiet: true
            text: "Reading the board\u2026"
        }
        Words {
            objectName: "boardsMore"
            visible: page.board.more
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.topMargin: Look.s
            wrapMode: Text.Wrap
            quiet: true
            text: "Jira has more tickets than are shown here."
        }
        // "Send to Agent" stands still at the left: a card far to the right can be dropped, and a failure stays in sight.
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: Look.m
            spacing: Look.s
            BoardColumn {
                objectName: "boardColumn_send"
                title: "Send to Agent"
                model: page.boards.sends
                delegate: Send {}
                header: Words {
                    width: ListView.view.width
                    height: implicitHeight + Look.m
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    quiet: true
                    text: "Drop a ticket here"
                }
                DropArea {
                    id: drop
                    anchors.fill: parent
                    keys: ["switchyard-board-ticket"]
                    onDropped: (event) => { page.boards.send(event.source.ticketKey); event.accept() }
                    Rectangle { anchors.fill: parent; radius: Look.cardRadius; visible: drop.containsDrag; color: Qt.alpha(Look.focus, 0.25) }
                }
            }
            Flickable {
                id: sideways
                objectName: "boardsSideways"
                Layout.fillWidth: true
                Layout.fillHeight: true
                contentWidth: Math.max(width, row.implicitWidth)
                contentHeight: height
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                flickableDirection: Flickable.HorizontalFlick
                QQC2.ScrollBar.horizontal: ThinBar {}
                RowLayout {
                    id: row
                    height: sideways.height
                    spacing: Look.s
                    Repeater {
                        model: page.boards.columns
                        delegate: BoardColumn {
                            required property var modelData
                            required property int index
                            objectName: "boardColumn_" + (index + 1)
                            title: modelData.name
                            model: modelData.rows
                            delegate: Card {}
                            DropArea {
                                id: moveDrop
                                anchors.fill: parent
                                enabled: page.boards.moves
                                keys: ["switchyard-board-ticket"]
                                // Not the ticket's own column, nor one without a status: those are not marked either.
                                onEntered: (event) => {
                                    event.accepted = page.boards.moveTargets(event.source.ticketKey).some(t => t.column === index)
                                }
                                onDropped: (event) => { page.boards.move(event.source.ticketKey, index); event.accept() }
                                Rectangle {
                                    objectName: "boardDrop_" + (index + 1)
                                    anchors.fill: parent
                                    radius: Look.cardRadius
                                    visible: moveDrop.containsDrag
                                    color: Qt.alpha(Look.focus, 0.25)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    SyDialog {
        id: moveDialog
        objectName: "boardMoveDialog"
        title: "Move ticket"
        preferredWidth: Look.size(420)
        readonly property var question: page.boards.question
        // Only over this page: an answer that comes while another is shown waits.
        function follow() {
            if (question.key && page.visible) open()
            else close()
        }
        onQuestionChanged: Qt.callLater(follow)
        Connections { target: page; function onVisibleChanged() { Qt.callLater(moveDialog.follow) } }
        onRejected: page.boards.answerMove(question.board, question.key, "")
        ColumnLayout {
            spacing: Look.s
            Words {
                objectName: "boardMoveQuestion"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Move " + (moveDialog.question.key || "") + " to:"
            }
            Repeater {
                model: moveDialog.question.choices || []
                delegate: ActionButton {
                    required property var modelData
                    objectName: "boardMoveChoice_" + modelData.id
                    Layout.fillWidth: true
                    text: modelData.name
                    onClicked: page.boards.answerMove(moveDialog.question.board, moveDialog.question.key, modelData.id)
                }
            }
            DialogButtons {
                cancelName: "boardMoveCancel"
                acceptText: ""
                onRejected: moveDialog.reject()
            }
        }
    }

    SyDialog {
        id: repoDialog
        objectName: "boardRepoDialog"
        title: "Choose repository"
        preferredWidth: Look.size(520)
        property string ticketKey
        property string reason
        function ask(key, suggestion) {
            ticketKey = key
            reason = suggestion ? suggestion.reason || "" : ""
            // Without a suggestion none is filled in: Return would send the ticket to one nobody chose.
            const path = suggestion && suggestion.primary ? suggestion.primary.path : ""
            repo.currentIndex = repo.find(path)
            repo.editText = path
            const known = app.repos.find(r => r.path === path)
            base.text = known ? known.default_base_branch || "" : ""
            open()
        }
        ColumnLayout {
            spacing: Look.l
            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; text: repoDialog.ticketKey + " needs a repository before it is moved." }
            LabeledField {
                label: "Repo"
                EditableDropdown {
                    id: repo
                    objectName: "boardRepoBox"
                    Layout.fillWidth: true
                    Accessible.name: "Repo"
                    model: app.repos.map(r => r.path)
                    // Picked or typed: another repository has its own base branch.
                    property string last
                    onEditTextChanged: {
                        if (editText === last) return
                        last = editText
                        const known = app.repos.find(r => r.path === editText)
                        base.text = known ? known.default_base_branch || "" : ""
                    }
                }
                Words { visible: text !== ""; text: repoDialog.reason; quiet: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
            }
            LabeledField {
                label: "Base branch"
                EntryField { id: base; objectName: "boardRepoBase"; Layout.fillWidth: true; mono: true; Accessible.name: "Base branch" }
            }
            DialogButtons {
                objectName: "boardRepoButtons"
                acceptText: "Send"
                acceptEnabled: repo.editText.trim() !== ""
                onRejected: repoDialog.close()
                onAccepted: { page.boards.send(repoDialog.ticketKey, repo.editText, base.text); repoDialog.close() }
            }
        }
    }
}
