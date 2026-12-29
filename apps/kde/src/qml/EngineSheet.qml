import QtQuick
import QtQuick.Layouts

/// Continue an agent with another engine: an optional remark for it, and, for an agent at work, when.
SyDialog {
    id: sheet
    objectName: "engineSheet"
    preferredWidth: Look.size(480)
    property string agentId
    property string engine
    property string engineName
    property string workingName
    property bool working: false
    property bool privacy: false
    property bool busy: false
    property var gaps: []
    /// The gaps were accepted by a press; they stay accepted when the sheet has to ask `when` again.
    property bool gapsAccepted: false
    /// What was chosen for an agent at work, kept for "Continue anyway".
    property string when: ""
    readonly property bool gapsShown: gaps.length > 0
    readonly property string question: "Anything to add for " + engineName + "?"
    title: "Continue with " + engineName
    /// Counts the openings: an answer to an earlier one changes nothing here.
    property int ticket: 0
    // While the switch is on its way the sheet stays, so that what Core answers is seen.
    closable: !busy
    /// The switch was taken.
    signal done(string agent)
    /// The second click of a double click must not accept the gaps that the first one brought up.
    property bool armed: true
    onGapsShownChanged: if (gapsShown) { armed = false; armer.restart() }
    Timer { id: armer; interval: 400; onTriggered: sheet.armed = true }

    /// `agent` as app.agent() gives it.
    function ask(agent, engine, name) {
        ++ticket
        agentId = agent.id
        sheet.engine = engine
        engineName = name
        workingName = app.kindByWire[agent.agent] ? app.kindByWire[agent.agent].name : agent.agent
        working = agent.atWork === true
        privacy = !app.engineNoticeSeen(engine)
        busy = false
        gaps = []
        gapsAccepted = false
        when = ""
        buttons.error = ""
        remark.text = ""
        open()
    }
    /// At the gaps of a switch that was asked elsewhere: they are accepted or left here.
    function askGaps(agent, engine, name, found, chosen) {
        ask(agent, engine, name)
        when = chosen
        gaps = found
    }
    function send(chosen) {
        when = chosen
        busy = app.engineSwitch.supported
        buttons.error = ""
        if (privacy) app.setEngineNoticeSeen(engine)
        app.engineSwitch.switchTo(agentId, engine, remark.text.trim(), chosen, gapsShown || gapsAccepted, ticket)
    }

    Connections {
        target: app.engineSwitch
        function onSwitched(id, ticket) { if (ticket > 0 && ticket === sheet.ticket) { sheet.close(); sheet.done(id) } }
        function onRefused(id, why, gaps, message, ticket) {
            if (ticket !== sheet.ticket) return
            sheet.busy = false
            if (why === "working") {
                sheet.working = true
                if (sheet.gapsShown) { sheet.gapsAccepted = true; sheet.gaps = [] }
            }
            else if (why === "gaps") sheet.gaps = gaps
            else buttons.error = app.plainText(message)
        }
        function onFailed(id, call, message, ticket) {
            if (ticket !== sheet.ticket || call !== "sessions.switch_engine") return
            sheet.busy = false
            buttons.error = app.plainText(message)
        }
    }

    Words {
        objectName: "engineWorking"
        visible: sheet.working && !sheet.gapsShown
        wrapMode: Text.Wrap
        text: sheet.workingName + " is working. Switching stops it in the middle of its turn."
    }
    Words {
        objectName: "engineGaps"
        visible: sheet.gapsShown
        wrapMode: Text.Wrap
        text: "Not all of the conversation could be read:\n" + sheet.gaps.join("\n")
    }
    ColumnLayout {
        spacing: Look.xs
        Words { Layout.fillWidth: true; wrapMode: Text.Wrap; text: sheet.question }
        EntryField {
            id: remark
            objectName: "engineRemark"
            Layout.fillWidth: true
            Accessible.name: sheet.question
        }
    }
    Words {
        objectName: "enginePrivacy"
        visible: sheet.privacy
        wrapMode: Text.Wrap
        quiet: true
        small: true
        text: "The conversation of this agent is given to " + sheet.engineName + " and its provider."
    }

    footer: DialogButtons {
        id: buttons
        objectName: "engineButtons"
        acceptText: sheet.gapsShown ? "Continue anyway" : sheet.working ? "When it has finished" : sheet.title
        busy: sheet.busy
        acceptEnabled: !sheet.gapsShown || sheet.armed
        cancelEnabled: !sheet.busy
        // Reading less than all of it is said by a press, not by the Return that sent the remark.
        enterSubmits: !sheet.gapsShown
        onRejected: sheet.close()
        onAccepted: sheet.send(sheet.gapsShown ? sheet.when : sheet.working ? "finished" : "")
        ActionButton {
            objectName: "engineButtonsNow"
            visible: sheet.working && !sheet.gapsShown
            enabled: !sheet.busy
            text: "Switch now"
            onClicked: sheet.send("now")
        }
    }
}
