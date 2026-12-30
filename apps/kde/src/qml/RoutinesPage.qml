import QtQuick
import QtQuick.Layouts

/// Agents that start by themselves at set times (docs/api.md "Routines"; app.routines). Names and prompts can come from
/// an agent: shown as plain text only.
Item {
    id: page
    objectName: "routinesPage"
    signal openAgent(string id)
    readonly property var routines: app.routines

    Rectangle { anchors.fill: parent; color: Look.page }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            title: "Routines"
            sub: "An agent that starts by itself at set times with a set prompt."
            ActionButton {
                objectName: "routineNew"
                kind: "primary"
                text: "New routine"
                icon.name: "list-add"
                onClicked: form.edit("")
            }
        }
        PageBody {
            id: body
            Layout.fillWidth: true
            Layout.fillHeight: true
            maxWidth: 900
            component Problem: Words { visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; color: Look.toneInk("bad") }
            Problem { objectName: "routinesError"; text: page.routines.error }
            Problem { objectName: "routinesCoreProblem"; text: page.routines.coreProblem }
            Problem { objectName: "routinesConnectionsError"; text: page.routines.connectionsError }
            ActionButton {
                objectName: "routinesRetry"
                visible: page.routines.error !== "" || page.routines.connectionsError !== ""
                text: "Try again"
                onClicked: page.routines.retry()
            }
            Words {
                objectName: "routinesEmpty"
                visible: page.routines.loaded && cards.count === 0
                         && page.routines.error === "" && page.routines.coreProblem === "" && page.routines.connectionsError === ""
                quiet: true
                text: "No routines yet."
            }
            Repeater {
                id: cards
                model: page.routines.rows
                RoutineCard {
                    Layout.fillWidth: true
                    onEditAsked: form.edit(key)
                    onRemoveAsked: removal.ask(key)
                    onOpenAgent: (id) => page.openAgent(id)
                }
            }
        }
    }

    // A notice of a proposal leads here: its routine is brought into sight, the keyboard on "Reject", which approves nothing.
    Timer {
        interval: 100
        running: page.visible && page.routines.focused !== ""
        repeat: true
        onTriggered: {
            for (let i = 0; i < cards.count; ++i) {
                const card = cards.itemAt(i)
                if (!card || card.key !== page.routines.focused || card.height <= 0) continue
                body.contentY = Math.max(0, Math.min(card.mapToItem(body.contentItem, 0, 0).y - Look.s, body.contentHeight - body.height))
                card.takeFocus()
                page.routines.unfocus()
            }
        }
    }

    RoutineForm { id: form }

    SyDialog {
        id: removal
        objectName: "routineRemove"
        property string routine: ""
        property string words: ""
        function ask(id) { routine = id; words = page.routines.deleteQuestion(id); open() }
        preferredWidth: Look.size(480)
        title: "Delete routine"
        Words { objectName: "routineRemoveText"; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; text: removal.words }
        footer: DialogButtons {
            objectName: "routineRemoveButtons"
            acceptText: "Delete"
            destructive: true
            onRejected: removal.close()
            onAccepted: {
                page.routines.remove(removal.routine)
                removal.close()
            }
        }
    }
}
