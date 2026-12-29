import QtQuick
import QtQuick.Layouts

/// The switch at a limit and the priority of the engines (docs/api.md "Switching the engine"). The same view in the Info
/// tab of an agent and in Settings. It shows `value` ({on, order: [{agent, use}]}) and says every change in `changed`
/// with the whole new value; it stores nothing itself. An engine this app does not know keeps its place in the order.
ColumnLayout {
    id: choice
    /// What is shown when nothing is stored: the fresh-install value of Core (switch off, all three engines used).
    readonly property var fresh: ({ on: false, order: [{ agent: "claude", use: true }, { agent: "codex", use: true }, { agent: "opencode", use: true }] })
    property var value: fresh
    property string priorityTitle: "Priority"
    /// Tells the copies of this view apart by name: the Info tab of an agent and Settings both show it.
    property string namePrefix: "info"
    signal changed(var next)
    spacing: Look.s
    Layout.fillWidth: true

    readonly property var known: ["claude", "codex", "opencode"]
    function nameOf(wire) { const kind = app.kindByWire[wire]; return kind ? kind.name : wire }
    /// The engines this app knows, each once, in the order of the value; the missing ones after them, not used.
    readonly property var rows: {
        const seen = [], out = []
        for (const entry of value.order || [])
            if (known.indexOf(entry.agent) >= 0 && seen.indexOf(entry.agent) < 0) { seen.push(entry.agent); out.push({ agent: entry.agent, use: entry.use === true }) }
        for (const agent of known)
            if (seen.indexOf(agent) < 0) out.push({ agent: agent, use: false })
        return out
    }
    /// The whole order to store: the rows take the places of the known engines; an unknown one keeps its own place.
    function fullOrder(list) {
        const out = []
        let next = 0
        for (const entry of value.order || []) {
            if (known.indexOf(entry.agent) < 0) { out.push(entry); continue }
            if (next < list.length) out.push(list[next++])
        }
        while (next < list.length) out.push(list[next++])
        return out
    }
    function setUse(agent, use) {
        changed({ on: value.on === true, order: fullOrder(rows.map(row => row.agent === agent ? { agent: agent, use: use } : row)) })
    }
    /// A move by a button: the keyboard, when the button had it, goes with the engine.
    function moveFrom(button, agent, by) {
        const held = button.activeFocus, reason = button.focusReason
        moveRow(agent, by)
        const place = places.itemAt(rows.findIndex(row => row.agent === agent))
        if (!held || !place) return
        const same = by < 0 ? place.up : place.down
        const to = same.visible ? same : by < 0 ? place.down : place.up
        to.forceActiveFocus(reason)
    }
    function moveRow(agent, by) {
        const list = rows.slice()
        const at = list.findIndex(row => row.agent === agent), to = at + by
        if (at < 0 || to < 0 || to >= list.length) return
        const moved = list[at]; list[at] = list[to]; list[to] = moved
        changed({ on: value.on === true, order: fullOrder(list) })
    }
    readonly property var ticked: fullOrder(rows).filter(entry => known.indexOf(entry.agent) >= 0 && entry.use === true)
    readonly property bool openCodeNotLast: {
        const at = ticked.findIndex(entry => entry.agent === "opencode")
        return at >= 0 && at < ticked.length - 1
    }
    readonly property string asksLess: ticked.map(entry => {
        const kind = app.kindByWire[entry.agent]
        return kind && kind.asks_less ? kind.asks_less : ""
    }).filter(line => line !== "").join("\n")

    ToggleOption {
        id: switchOn
        objectName: choice.namePrefix + "LimitOnBox"
        Layout.fillWidth: true
        text: "Switch engine at a limit"
        checked: choice.value.on === true
        onToggled: {
            choice.changed({ on: checked, order: choice.fullOrder(choice.rows) })
            checked = Qt.binding(() => choice.value.on === true)
        }
    }
    Words {
        objectName: choice.namePrefix + "LimitGivenAway"
        visible: choice.value.on === true
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        quiet: true
        small: true
        text: "At a limit the conversation is given to these engines and their providers without a question." + (choice.asksLess !== "" ? "\n" + choice.asksLess : "")
    }
    Words {
        objectName: choice.namePrefix + "LimitPriority"
        Layout.fillWidth: true
        Layout.topMargin: Look.s
        font.weight: Font.DemiBold
        text: choice.priorityTitle
    }
    // One row for each place, never made anew: a report under a pressed button or a focused one must not take it away.
    Repeater {
        id: places
        model: choice.known.length
        delegate: RowLayout {
            id: line
            required property int index
            readonly property var entry: choice.rows[index]
            readonly property Item up: upButton
            readonly property Item down: downButton
            Layout.fillWidth: true
            spacing: Look.s
            Words {
                objectName: choice.namePrefix + "LimitNumber_" + line.entry.agent
                text: (line.index + 1) + "."
                quiet: true
            }
            Tick {
                objectName: choice.namePrefix + "LimitUse_" + line.entry.agent
                Layout.fillWidth: true
                text: choice.nameOf(line.entry.agent)
                checked: line.entry.use
                onToggled: {
                    choice.setUse(line.entry.agent, checked)
                    checked = Qt.binding(() => line.entry.use)
                }
            }
            ActionButton {
                id: upButton
                objectName: choice.namePrefix + "LimitUp_" + line.entry.agent
                visible: line.index > 0
                kind: "ghost"
                icon.name: "go-up"
                tip: "Move " + choice.nameOf(line.entry.agent) + " up"
                Accessible.name: "Move " + choice.nameOf(line.entry.agent) + " up"
                onClicked: choice.moveFrom(this, line.entry.agent, -1)
            }
            ActionButton {
                id: downButton
                objectName: choice.namePrefix + "LimitDown_" + line.entry.agent
                visible: line.index < choice.rows.length - 1
                kind: "ghost"
                icon.name: "go-down"
                tip: "Move " + choice.nameOf(line.entry.agent) + " down"
                Accessible.name: "Move " + choice.nameOf(line.entry.agent) + " down"
                onClicked: choice.moveFrom(this, line.entry.agent, 1)
            }
        }
    }
    Words {
        objectName: choice.namePrefix + "LimitOpenCodeNote"
        visible: choice.openCodeNotLast
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        quiet: true
        small: true
        text: "OpenCode tells no limits: nothing goes on by itself from it at its own limit."
    }
}
