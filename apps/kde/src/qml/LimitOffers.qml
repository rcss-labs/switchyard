import QtQuick
import QtQuick.Layouts

/// The buttons under a limit line: the engines that can start and are not at their limit, then those at it, with the
/// time they are new at. Core is asked when the line appears (`active`), not on every redraw of the page.
RowLayout {
    id: offers
    objectName: "limitOffers"
    property var agent: ({})
    /// The line is shown and Core would take a switch of this agent.
    property bool active: false
    signal continueAsked(string engine, string name)

    readonly property string agentId: agent.id || ""
    readonly property string workingEngine: agent.agent || ""
    property var options: []
    /// An engine at its limit whose reset has passed counts as free.
    function atLimit(option) { return !!option.limitReached && !!option.resetsAt && option.resetsAt.getTime() > app.limits.now }
    readonly property var choices: {
        const usable = options.filter(option => option.available && option.agent !== workingEngine)
        return usable.filter(option => !atLimit(option)).concat(usable.filter(option => atLimit(option)))
    }

    function load() { if (agentId !== "") app.engineSwitch.options(agentId) }
    onActiveChanged: if (active) load()
    onAgentIdChanged: { options = []; if (active) load() }
    // What the choices depend on: a changed state, engines or connection asks again.
    readonly property string reloadKey: [agent.state || "", JSON.stringify(agent.engines || []), app.connectionState].join("|")
    onReloadKeyChanged: if (active) load()
    Connections {
        target: app.engineSwitch
        function onOptionsLoaded(id, loaded) { if (id === offers.agentId) offers.options = loaded }
        function onFailed(id, call) { if (id === offers.agentId && call === "sessions.switch_options") retry.restart() }
    }
    // A failed answer is asked again after a while, not at once.
    Timer { id: retry; interval: 5000; onTriggered: if (offers.active) offers.load() }

    visible: active && choices.length > 0
    spacing: Look.m
    Layout.fillWidth: true
    Layout.leftMargin: Look.xl
    Layout.rightMargin: Look.xl
    Layout.bottomMargin: Look.s

    Repeater {
        model: offers.choices
        delegate: RowLayout {
            required property var modelData
            spacing: Look.s
            ActionButton {
                objectName: "limitOffer_" + modelData.agent
                text: "Continue with " + modelData.name
                onClicked: offers.continueAsked(modelData.agent, modelData.name)
            }
            Words {
                objectName: "limitOfferNewAt_" + modelData.agent
                visible: offers.atLimit(modelData)
                quiet: true
                text: visible ? "New at " + app.limits.clock(modelData.resetsAt, app.limits.now) : ""
            }
        }
    }
}
