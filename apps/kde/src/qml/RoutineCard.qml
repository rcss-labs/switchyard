import QtQuick
import QtQuick.Layouts

/// One routine: when and where it runs, what it can reach, its runs, and apart from what is in use, what an agent asks for.
Rectangle {
    id: card
    required property var row
    required property string key
    signal editAsked()
    signal removeAsked()
    signal openAgent(string id)

    // Approve and Reject wait a moment after what is on screen of a proposal appears, changes or moves: a click meant for
    // what stood there before answers nothing, and nothing is approved that nobody had time to read.
    readonly property string at: row.proposal.at || ""
    property bool settled: false
    readonly property string said: at + JSON.stringify([row.proposal.heading, row.proposal.rows, row.proposal.why])
    onSaidChanged: hold()
    onYChanged: hold() // a card above came, went or grew
    onVisibleChanged: hold() // the wait starts when the card is seen
    Component.onCompleted: hold()
    function hold() {
        settled = false
        if (visible) settle.restart()
        else settle.stop()
    }
    Timer { id: settle; interval: 1000; onTriggered: card.settled = true }
    // The card, not a button: a key meant for elsewhere answers nothing.
    function takeFocus() { card.forceActiveFocus(Qt.TabFocusReason) }

    objectName: "routine_" + key
    implicitHeight: column.implicitHeight + Look.m * 2
    radius: Look.cardRadius
    color: Look.card
    border.color: activeFocus ? Look.focus : Look.line
    border.width: activeFocus ? 2 : 1
    Accessible.role: Accessible.Grouping
    Accessible.name: row.name

    component Line: Words { Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; visible: text !== "" }
    component Run: ColumnLayout {
        id: run
        property var held: ({})
        property string name
        Layout.fillWidth: true
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.s
            Words { objectName: run.name; Layout.fillWidth: true; wrapMode: Text.Wrap; text: run.held.line || "" }
            ActionButton {
                objectName: run.name + "-open"
                visible: !!run.held.session
                kind: "ghost"
                text: "Open agent"
                Accessible.name: "Open agent of " + (run.held.line || "")
                onClicked: card.openAgent(run.held.session)
            }
            Words { visible: run.held.gone === true; quiet: true; small: true; text: "Its agent is gone" }
        }
        Line { small: true; maximumLineCount: 6; elide: Text.ElideRight; color: run.held.needsYou ? Look.toneInk("attention") : Look.quiet; text: run.held.words || "" }
    }

    ColumnLayout {
        id: column
        x: Look.m
        y: Look.m
        width: parent.width - Look.m * 2
        spacing: Look.xs

        RowLayout {
            Layout.fillWidth: true
            spacing: Look.s
            Line { objectName: "routineName-" + card.key; font.weight: Font.DemiBold; font.pixelSize: Look.size(15); text: card.row.name }
            Toggle {
                id: on
                objectName: "routineOn-" + card.key
                visible: card.row.approved
                enabled: !card.row.busy
                checked: card.row.on
                Accessible.name: "On, " + card.row.name
                onClicked: {
                    app.routines.enable(card.key, checked)
                    checked = Qt.binding(() => card.row.on) // what Core says counts
                }
            }
        }
        Line { objectName: "routineStatus-" + card.key; font.weight: Font.Medium; text: card.row.status }
        Line { objectName: "routineLine-" + card.key; visible: card.row.approved; quiet: true; text: card.row.line }
        Line { objectName: "routineReach-" + card.key; visible: card.row.approved; quiet: true; text: card.row.reach }
        Run { visible: card.row.approved && !!card.row.lastRun.line; held: card.row.lastRun; name: "routineLast-" + card.key }
        Line { objectName: "routineProblem-" + card.key; color: Look.toneInk("bad"); text: card.row.problem }

        Rectangle {
            objectName: "routineProposal-" + card.key
            onYChanged: card.hold()
            visible: card.at !== ""
            Layout.fillWidth: true
            Layout.topMargin: Look.xs
            implicitHeight: asked.implicitHeight + Look.s * 2
            radius: Look.radius
            color: Qt.tint(Look.card, Look.toneWash("attention"))
            ColumnLayout {
                id: asked
                x: Look.s
                y: Look.s
                width: parent.width - Look.s * 2
                spacing: Look.s
                Line { objectName: "routineProposed-" + card.key; font.weight: Font.DemiBold; color: Look.toneInk("attention"); text: card.row.proposal.heading || "" }
                Repeater {
                    model: (card.row.proposal.rows || []).length
                    ColumnLayout {
                        id: fact
                        required property int index
                        readonly property var held: (card.row.proposal.rows || [])[index] || ({})
                        Layout.fillWidth: true
                        spacing: 0
                        Accessible.role: Accessible.StaticText
                        Accessible.name: (held.label || "") + (held.changed ? ", changed. Now: " + held.before + ". Proposed: " : ": ") + (held.after || "")
                        Words { small: true; quiet: true; font.weight: Font.DemiBold; text: (fact.held.label || "") + (fact.held.changed ? " \u00b7 changed" : "") }
                        Line { visible: fact.held.changed === true; quiet: true; text: "Now: " + (fact.held.before || "") }
                        Line { objectName: "routineFact-" + card.key + "-" + fact.index; text: (fact.held.changed ? "Proposed: " : "") + (fact.held.after || "") }
                    }
                }
                Line { objectName: "routineWhy-" + card.key; color: Look.toneInk("bad"); text: card.row.proposal.why || "" }
                RowLayout {
                    Layout.alignment: Qt.AlignRight
                    spacing: Look.s
                    ActionButton {
                        objectName: "routineRetry-" + card.key
                        visible: !!card.row.proposal.why
                        text: "Try again"
                        onClicked: app.routines.retry()
                    }
                    ActionButton {
                        id: reject
                        objectName: "routineReject-" + card.key
                        enabled: !card.row.busy && card.settled
                        text: "Reject"
                        Accessible.name: "Reject, " + card.row.name
                        onClicked: app.routines.reject(card.key, card.at)
                    }
                    ActionButton {
                        objectName: "routineApprove-" + card.key
                        enabled: !card.row.busy && card.settled && card.row.proposal.known === true
                        text: "Approve"
                        Accessible.name: "Approve, " + card.row.name
                        /// The proposal that stood there when the button went down.
                        property string seen: ""
                        onPressed: seen = card.at
                        onCanceled: seen = ""
                        onClicked: {
                            const at = seen || card.at
                            seen = ""
                            app.routines.approve(card.key, at)
                        }
                    }
                }
            }
        }

        ActionButton {
            objectName: "routineRuns-" + card.key
            visible: card.row.approved
            kind: "ghost"
            text: "Runs"
            icon.name: card.row.open ? "arrow-down" : "arrow-right"
            Accessible.name: "Runs of " + card.row.name
            Accessible.description: card.row.open ? "Shown" : "Hidden"
            onClicked: app.routines.showRuns(card.key, !card.row.open)
        }
        Line { visible: card.row.approved && card.row.open && card.row.runs.length === 0; quiet: true; text: "No runs yet." }
        Repeater {
            model: card.row.approved && card.row.open ? card.row.runs.length : 0
            Run {
                required property int index
                held: card.row.runs[index] || ({})
                name: "routineRun-" + card.key + "-" + index
            }
        }
        RowLayout {
            visible: card.row.approved
            Layout.alignment: Qt.AlignRight
            spacing: Look.s
            ActionButton {
                objectName: "routineRunNow-" + card.key
                enabled: !card.row.busy
                text: "Run now"
                Accessible.name: "Run now, " + card.row.name
                onClicked: app.routines.runNow(card.key)
            }
            ActionButton { objectName: "routineEdit-" + card.key; text: "Edit"; Accessible.name: "Edit, " + card.row.name; onClicked: card.editAsked() }
            ActionButton { objectName: "routineDelete-" + card.key; enabled: !card.row.busy; text: "Delete"; Accessible.name: "Delete, " + card.row.name; onClicked: card.removeAsked() }
        }
    }
}
