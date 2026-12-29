import QtQuick
import QtQuick.Layouts

/// The switch at a limit of one agent, in its Info tab: what counts for it, from Settings or its own choice, and a change
/// for this agent only. The rows show a pending value at once; after an error, which is shown, the stored one again.
ColumnLayout {
    id: wrap
    property var agent: ({})
    readonly property string agentId: agent.id || ""
    readonly property var settingsValue: app.settings.on_limit || limitChoice.fresh
    // The controller keeps what is not answered yet, for each agent: nothing is lost when another one is shown.
    property int revision: 0
    Connections { target: app.engineSwitch; function onLimitChanged() { wrap.revision++ } }
    readonly property var pending: revision >= 0 && app.engineSwitch.pendingLimit(agentId)
    readonly property bool waiting: pending.value !== undefined
    readonly property string problem: revision >= 0 ? app.plainText(app.engineSwitch.limitProblem(agentId)) : ""
    readonly property var shown: waiting ? (pending.value || settingsValue) : (agent.ownLimit || settingsValue)
    readonly property bool fromSettings: waiting ? !pending.value : !agent.ownLimit

    spacing: Look.s
    Layout.fillWidth: true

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
            onClicked: app.engineSwitch.setOnLimit(wrap.agentId)
        }
        Item { Layout.fillWidth: true }
    }
    OnLimitChoice {
        id: limitChoice
        objectName: "infoLimitChoice"
        value: wrap.shown
        subject: wrap.agentId
        priorityTitle: "Priority"
        namePrefix: "info"
        onChanged: (next) => app.engineSwitch.setOnLimit(wrap.agentId, next)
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
