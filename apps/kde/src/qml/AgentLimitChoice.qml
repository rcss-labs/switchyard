import QtQuick
import QtQuick.Layouts

/// The switch at a limit of one agent, in its Info tab: what counts for it, from Settings or its own choice, and a change
/// for this agent only. Changes are queued: one call at a time, and the newest value is the one sent next. The rows show
/// the pending value at once; it is dropped after the last answer, or after an error, which is shown.
ColumnLayout {
    id: wrap
    property var agent: ({})
    readonly property string agentId: agent.id || ""
    readonly property var settingsValue: app.settings.on_limit || limitChoice.fresh
    /// {value}: the newest change not yet answered; value null is "Use the default".
    property var pending: null
    property bool sending: false
    property string problem: ""
    readonly property var shown: pending ? (pending.value || settingsValue) : (agent.ownLimit || settingsValue)
    readonly property bool fromSettings: pending ? !pending.value : !agent.ownLimit

    spacing: Look.s
    Layout.fillWidth: true
    onAgentIdChanged: { pending = null; problem = "" }

    function send(value) {
        pending = { value: value }
        problem = ""
        sendNext()
    }
    function sendNext() {
        if (sending || pending === null) return
        const request = pending, id = agentId, params = { id: id }
        if (request.value) params.on_limit = request.value
        sending = true
        app.call("sessions.on_limit", params, function(ok, r, message) {
            sending = false
            if (id !== agentId) { if (pending === request) pending = null; return }
            if (!ok) { problem = app.plainText(message); pending = null; return }
            if (pending === request) pending = null
            else sendNext()
        })
    }

    Words {
        objectName: "limitHeading"
        Layout.fillWidth: true
        Layout.topMargin: Look.s
        font.weight: Font.DemiBold
        font.pixelSize: Look.size(15)
        text: "At a limit"
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: Look.m
        Words {
            objectName: "limitSource"
            quiet: true
            text: wrap.fromSettings ? "From Settings" : "Set for this agent"
        }
        ActionButton {
            objectName: "limitUseDefault"
            visible: !wrap.fromSettings
            kind: "link"
            text: "Use the default"
            onClicked: wrap.send(null)
        }
        Item { Layout.fillWidth: true }
    }
    OnLimitChoice {
        id: limitChoice
        objectName: "infoLimitChoice"
        value: wrap.shown
        priorityTitle: "Priority"
        namePrefix: "info"
        onChanged: (next) => wrap.send(next)
    }
    Words {
        objectName: "limitProblem"
        visible: text !== ""
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        color: Look.toneInk("bad")
        text: wrap.problem
    }
}
