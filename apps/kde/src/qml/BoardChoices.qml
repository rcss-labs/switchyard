import QtQuick
import QtQuick.Layouts

/// In the Jira card of Settings > Sources: which boards the page "Jira boards" shows, and which status "In Progress"
/// means on each. It is saved with the rest of the card.
ColumnLayout {
    id: choices
    /// `jira_boards` as the fields say it: [{id, name, in_progress?}].
    property var chosen: []
    property bool filled: false
    visible: app.boards.supported
    Layout.fillWidth: true
    spacing: 0

    function fill(stored) {
        if (stored === undefined) return
        filled = true
        if (JSON.stringify(stored) !== JSON.stringify(chosen)) chosen = stored
    }
    function setStatus(id, status) {
        chosen = chosen.map(b => {
            if (b.id !== id) return b
            const out = { id: b.id, name: b.name }
            if (status !== "") out.in_progress = status
            return out
        })
    }

    SettingRow {
        label: "Boards"
        hint: "Shown on the page Jira boards."
        ActionButton { objectName: "boardsChoose"; text: "Choose boards\u2026"; onClicked: dialog.begin() }
    }
    Repeater {
        // By id, so that a choice does not make the rows anew under the keyboard.
        model: choices.chosen.map(b => b.id).join("\n").split("\n").filter(id => id !== "")
        delegate: SettingRow {
            id: row
            required property string modelData
            readonly property var board: choices.chosen.find(b => String(b.id) === modelData) || ({ id: 0, name: "" })
            readonly property string wanted: board.in_progress || ""
            readonly property var options: {
                const known = app.boards.statuses[modelData] || []
                const out = [{ id: "", name: "Find it by itself" }].concat(known)
                // Not read yet, or gone from the board: the stored choice stays a choice.
                if (wanted !== "" && !out.some(s => s.id === wanted)) out.push({ id: wanted, name: "Status " + wanted })
                return out
            }
            label: board.name
            hint: "In Progress means"
            more: Words {
                objectName: "boardStatusProblem_" + row.modelData
                readonly property string problem: app.boards.statusProblems[row.modelData] || ""
                visible: problem !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: Look.toneInk("bad")
                text: "The statuses of this board could not be read: " + problem
            }
            Component.onCompleted: app.boards.askStatuses(Number(modelData))
            Dropdown {
                id: status
                objectName: "boardProgress_" + row.modelData
                implicitWidth: Look.size(220)
                textRole: "name"
                model: row.options
                currentIndex: Math.max(0, row.options.findIndex(s => s.id === row.wanted))
                Accessible.name: "In Progress means, " + row.board.name
                onActivated: (index) => choices.setStatus(row.board.id, row.options[index].id)
                onModelChanged: currentIndex = Qt.binding(() => Math.max(0, row.options.findIndex(s => s.id === row.wanted)))
            }
        }
    }

    SyDialog {
        id: dialog
        objectName: "boardsDialog"
        title: "Choose boards"
        preferredWidth: Look.size(520)
        /// The check marks: boards of an earlier search stay chosen.
        property var picked: []
        function begin() {
            picked = choices.chosen.slice()
            search.clear()
            app.boards.search("")
            open()
        }
        function toggle(board) {
            const others = picked.filter(b => b.id !== board.id)
            picked = others.length < picked.length ? others : others.concat([{ id: board.id, name: board.name }])
        }
        ColumnLayout {
            spacing: Look.s
            SearchBox {
                id: search
                objectName: "boardsSearch"
                Layout.fillWidth: true
                placeholderText: "Search boards"
                Accessible.name: placeholderText
                onTextChanged: if (dialog.visible) pause.restart()
                Timer { id: pause; interval: 300; onTriggered: app.boards.search(search.text) }
            }
            Words { visible: app.boards.searching; quiet: true; text: "Asking Jira\u2026" }
            Words {
                objectName: "boardsSearchProblem"
                visible: text !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: Look.toneInk("bad")
                text: app.boards.availableProblem
            }
            Words {
                visible: !app.boards.searching && app.boards.availableProblem === "" && app.boards.available.length === 0
                quiet: true
                text: "No boards found."
            }
            Repeater {
                model: app.boards.available
                delegate: Tick {
                    required property var modelData
                    objectName: "boardPick_" + modelData.id
                    Layout.fillWidth: true
                    text: modelData.name + (modelData.project ? " (" + modelData.project + ")" : "")
                    checked: dialog.picked.some(b => b.id === modelData.id)
                    onClicked: dialog.toggle(modelData)
                }
            }
            Words { visible: app.boards.availableMore; quiet: true; wrapMode: Text.Wrap; Layout.fillWidth: true; text: "There are more boards; search to find them." }
            DialogButtons {
                objectName: "boardsDialogButtons"
                acceptText: "Done"
                onRejected: dialog.close()
                onAccepted: {
                    // The meaning of In Progress of a board that stays is kept.
                    choices.chosen = dialog.picked.map(b => choices.chosen.find(c => c.id === b.id) || b)
                    dialog.close()
                }
            }
        }
    }
}
