import QtQuick
import QtQuick.Controls as QQC2

/// "Continue with another engine" from the agent's menu: the engines that have no tab, as the "+" of the tab bar offers
/// them. Core is asked when the menu item is chosen; an engine that cannot be chosen is shown disabled, with why.
QQC2.Menu {
    id: picker
    objectName: "enginePicker"
    property string agentId: ""
    /// The engines that have a tab already: {agent}.
    property var tabs: []
    /// The control the menu opens at.
    property Item anchorItem
    property var options: []
    property bool asked: false
    signal continueAsked(string engine, string name)
    width: Look.size(340)

    onAgentIdChanged: { asked = false; close() }
    function ask() { asked = true; app.engineSwitch.options(agentId) }
    Connections {
        target: app.engineSwitch
        function onOptionsLoaded(id, loaded) {
            if (id !== picker.agentId || !picker.asked) return
            picker.asked = false
            picker.options = app.limits.offerOrder(loaded.filter(option => !picker.tabs.some(tab => tab.agent === option.agent)), app.limits.now)
            if (picker.options.length > 0 && picker.anchorItem) picker.popup(picker.anchorItem, 0, picker.anchorItem.height + Look.xs)
        }
        function onFailed(id, call) { if (id === picker.agentId && call === "sessions.switch_options") picker.asked = false }
    }
    Repeater {
        model: picker.options
        delegate: QQC2.MenuItem {
            id: choice
            required property var modelData
            /// Why it cannot be chosen, or what to know before.
            readonly property string note: modelData.available ? modelData.warning || "" : modelData.reason || ""
            readonly property string limit: app.limits.limitWords(modelData, app.limits.now)
            objectName: "enginePick_" + modelData.agent
            text: "Continue with " + modelData.name
            enabled: modelData.available
            Accessible.name: [text, limit, note].filter(part => part !== "").join(". ")
            contentItem: Column {
                leftPadding: Look.s
                rightPadding: Look.s
                topPadding: Look.xs
                bottomPadding: Look.xs
                opacity: choice.enabled ? 1 : 0.6
                Words { width: parent.width - Look.s * 2; text: choice.text }
                Words { width: parent.width - Look.s * 2; visible: text !== ""; text: choice.note; wrapMode: Text.Wrap; quiet: true; small: true }
                Words { objectName: "enginePickLimit_" + choice.modelData.agent; width: parent.width - Look.s * 2; visible: text !== ""; text: choice.limit; quiet: true; small: true }
            }
            onTriggered: picker.continueAsked(modelData.agent, modelData.name)
        }
    }
}
