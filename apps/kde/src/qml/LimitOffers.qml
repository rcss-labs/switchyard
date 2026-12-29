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
    readonly property var choices: app.limits.offerOrder(options.filter(option => option.available && option.agent !== workingEngine), app.limits.now)

    // The buttons are made anew only for other engines or another order: a new answer must not take one from under a press.
    property var engines: []
    onChoicesChanged: {
        const next = choices.map(option => option.agent)
        if (next.join() !== engines.join()) engines = next
    }

    // Several of these change together when the line appears: asked once for all of them.
    function load() { if (active && agentId !== "") app.engineSwitch.options(agentId) }
    function ask() { Qt.callLater(load) }
    onActiveChanged: ask()
    onAgentIdChanged: { options = []; retry.interval = 5000; ask() }
    // What the choices depend on: a changed state, engines or connection asks again.
    readonly property string reloadKey: [agent.state || "", JSON.stringify(agent.engines || []), app.connectionState].join("|")
    onReloadKeyChanged: ask()
    Connections {
        target: app.engineSwitch
        function onOptionsLoaded(id, loaded) { if (id === offers.agentId) { offers.options = loaded; retry.interval = 5000 } }
        function onFailed(id, call) { if (id === offers.agentId && call === "sessions.switch_options") retry.restart() }
    }
    // A failed answer is asked again after a while, not at once, and less often each time.
    Timer { id: retry; objectName: "limitRetry"; interval: 5000; onTriggered: { interval = Math.min(interval * 2, 60000); offers.load() } }

    visible: active && choices.length > 0
    spacing: Look.m
    Layout.fillWidth: true
    Layout.leftMargin: Look.xl
    Layout.rightMargin: Look.xl
    Layout.bottomMargin: Look.s

    Repeater {
        model: offers.engines
        delegate: RowLayout {
            id: offer
            required property string modelData
            readonly property var option: offers.choices.find(option => option.agent === modelData) || ({})
            spacing: Look.s
            ActionButton {
                objectName: "limitOffer_" + offer.modelData
                text: "Continue with " + (offer.option.name || "")
                onClicked: offers.continueAsked(offer.modelData, offer.option.name)
            }
            Words {
                objectName: "limitOfferNewAt_" + offer.modelData
                visible: text !== ""
                quiet: true
                text: app.limits.limitWords(offer.option, app.limits.now)
            }
        }
    }
}
