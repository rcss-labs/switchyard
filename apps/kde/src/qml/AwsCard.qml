import QtQuick
import QtQuick.Layouts

/// The AWS card: the SSO profiles, and what is watched with them. There is no token. What is switched or typed here is
/// a draft of `Settings.aws`, saved with the page; the words and the rules are in C++ (connectors.h).
ConnectorCard {
    id: card
    objectName: "awsCard"
    service: "aws"
    visible: app.connectors.aws
    /// The draft, and what Core has, both with every field.
    property var draft: ({})
    property var stored: ({})
    readonly property bool filled: draft.alarms !== undefined
    readonly property var said: app.connectors.awsState
    // `said` changes whenever Core said something new about the profiles.
    readonly property var view: said && app.connectors.awsView(draft, stored)
    /// The amount's field holds something that is no amount.
    property bool amountBad: false
    readonly property string amountProblem: "Enter an amount in US dollars, 0 or more."
    /// The stored amount the field was filled from or last gave.
    property var amountShown

    /// Why the choices could not be saved before connecting.
    property string saveFailure: ""
    property bool savingFirst: false
    readonly property string failure: saveFailure !== "" ? saveFailure : app.connectors.awsFailure
    /// The command of a failed Connect that no profile's row says.
    readonly property string failureCommand: view && view.commands.indexOf(app.connectors.awsFailureCommand) < 0 ? app.connectors.awsFailureCommand : ""
    // Core asks the profiles, and for costs, as it has them stored: what the card shows is stored first.
    connectLogin: (login) => {
        if (savingFirst) return
        saveFailure = amountBad ? amountProblem : ""
        if (amountBad) return
        if (app.connectors.awsSame(draft, stored)) { app.connectors.open(login); return }
        savingFirst = true
        app.saveSettings({ aws: draft }, (ok, message) => {
            card.savingFirst = false
            if (ok) app.connectors.open(login)
            else card.saveFailure = message
        })
    }
    // What a failed Connect or save said goes with its cause.
    onAmountBadChanged: if (!amountBad && saveFailure === amountProblem) saveFailure = ""
    readonly property bool connected: said !== undefined && said.connected === true
    onConnectedChanged: if (connected) saveFailure = ""
    function fill(next) {
        if (next === undefined) return
        stored = app.connectors.awsSetting(app.settings.aws || {})
        draft = next
        show(false)
    }
    /// Puts the draft into the fields. One that already says so keeps what was typed, unless `anew`.
    function show(anew) {
        if (anew || tagKey.text.trim() !== draft.tag_key) tagKey.text = draft.tag_key
        if (anew || tagValue.text.trim() !== draft.tag_value) tagValue.text = draft.tag_value
        if (anew || !regions.activeFocus) regions.text = view.regions
        if (anew || amountShown !== draft.cost_min_usd) {
            amountShown = draft.cost_min_usd
            amount.text = app.connectors.awsAmountText(draft.cost_min_usd)
            amountBad = false
        }
    }
    function set(key, value) { draft = app.connectors.awsWith(draft, key, value) }
    function reset() {
        if (!filled) return
        saveFailure = ""
        draft = stored
        show(true)
    }
    onViewChanged: if (filled && !regions.activeFocus) regions.text = view.regions
    // The file of the profiles is read anew each time the card is opened.
    onVisibleChanged: if (visible) app.connectors.refreshAws()

    // The card is longer than a window: what gets the keyboard is brought into sight.
    readonly property Item keyboardAt: Window.activeFocusItem
    onKeyboardAtChanged: {
        let flick = card.parent, inside = keyboardAt
        while (inside && inside !== card) inside = inside.parent
        while (flick && flick.contentY === undefined) flick = flick.parent
        if (!inside || !flick) return
        const top = keyboardAt.mapToItem(flick.contentItem, 0, 0).y
        if (top - Look.m < flick.contentY) flick.contentY = Math.max(0, top - Look.m)
        else if (top + keyboardAt.height + Look.m > flick.contentY + flick.height) flick.contentY = top + keyboardAt.height + Look.m - flick.height
    }

    component Line: Words {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.m
        wrapMode: Text.Wrap
    }
    component Heading: Line {
        font.weight: Font.DemiBold
        font.pixelSize: Look.size(16)
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }
    component Divider: Rectangle {
        Layout.fillWidth: true
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        implicitHeight: 1
        color: Look.line
    }

    ColumnLayout {
        visible: card.failure !== ""
        Layout.fillWidth: true
        Layout.margins: Look.l
        spacing: Look.s
        Words {
            objectName: "awsFailure"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "\u25b2 " + card.failure
            color: Look.toneInk("attention")
            Accessible.role: Accessible.AlertMessage
            Accessible.name: card.failure
        }
        // A command is said once on the card: where a profile's row says it, it is copied there.
        CommandText {
            objectName: "awsFailureCommand"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            visible: card.failureCommand !== ""
            before: "Run"
            command: card.failureCommand
        }
        ActionButton {
            objectName: "awsCopyCommand"
            visible: card.failureCommand !== ""
            text: "Copy command"
            Accessible.name: "Copy command: " + card.failureCommand
            onClicked: app.connectors.copyCommand(card.failureCommand)
        }
    }

    // ---- profiles ----
    Divider {}
    Heading { objectName: "awsHeading-profiles"; Layout.topMargin: Look.m; Layout.bottomMargin: 0; text: "Profiles" }
    ColumnLayout {
        visible: card.said.error !== ""
        Layout.fillWidth: true
        Layout.margins: Look.l
        spacing: Look.s
        Words {
            objectName: "awsProfilesError"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: card.said.error
            color: Look.toneInk("bad")
        }
        ActionButton { objectName: "awsRetry"; text: "Try again"; icon.name: "view-refresh"; onClicked: app.connectors.refreshAws() }
    }
    CommandText {
        objectName: "awsNoProfile"
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.margins: Look.l
        Layout.topMargin: Look.s
        visible: card.said.none === true
        before: "No SSO profile found. Run"
        command: "aws configure sso"
        after: "."
    }
    Repeater {
        model: card.view.profiles.length
        SwitchRow {
            id: profile
            required property int index
            readonly property var info: card.view.profiles[index] || ({ name: "", lines: "", on: false, problem: "", command: "" })
            label: info.name
            hint: info.lines
            hintName: "awsProfileLines-" + info.name
            switchName: "awsProfile-" + info.name
            more: [
                Words {
                    objectName: "awsProfileProblem-" + profile.info.name
                    visible: profile.info.problem !== ""
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    wrapMode: Text.Wrap
                    font.pixelSize: Look.size(13)
                    color: Look.toneInk("attention")
                    text: "\u25b2 " + profile.info.problem
                    Accessible.role: Accessible.StaticText
                    Accessible.name: profile.info.name + ": " + profile.info.problem
                },
                RowLayout {
                    visible: profile.info.command !== ""
                    Layout.fillWidth: true
                    spacing: Look.s
                    CommandText {
                        objectName: "awsProfileCommand-" + profile.info.name
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        before: "Run"
                        command: profile.info.command
                    }
                    ActionButton {
                        objectName: "awsProfileCopy-" + profile.info.name
                        text: "Copy command"
                        Accessible.name: "Copy command: " + profile.info.command
                        onClicked: app.connectors.copyCommand(profile.info.command)
                    }
                }
            ]
            onToggled: card.draft = app.connectors.awsWithProfile(card.draft, card.stored, info.name, checked)
            Binding { target: profile; property: "checked"; value: profile.info.on; restoreMode: Binding.RestoreNone }
        }
    }
    Line {
        objectName: "awsHelp"
        Layout.topMargin: Look.s
        quiet: true
        text: "Switchyard only uses your SSO profiles. An agent can do whatever the profile it uses can do."
    }

    SettingRow {
        label: "Regions"
        heading: true
        labelName: "awsHeading-regions"
        hint: "Where alarms are looked for. Separate them with commas. Empty: the regions your profiles name."
        below: true
        EntryField {
            id: regions
            objectName: "awsRegions"
            Layout.fillWidth: true
            mono: true
            placeholderText: "From your profiles"
            Accessible.name: "Regions"
            onTextEdited: card.draft = app.connectors.awsWithRegions(card.draft, card.stored, text)
            onActiveFocusChanged: if (!activeFocus && card.filled) { text = card.view.regions; cursorPosition = 0 }
        }
    }

    // ---- alarms ----
    SwitchRow {
        id: alarms
        switchName: "awsAlarms"
        label: "Alarms in the Inbox"
        heading: true
        labelName: "awsHeading-alarms"
        onToggled: card.set("alarms", checked)
        Binding { target: alarms; property: "checked"; value: card.draft.alarms === true; restoreMode: Binding.RestoreNone }
    }
    GridLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.s
        // Tag and value beside each other where there is room.
        columns: width >= Look.size(520) ? 4 : 2
        columnSpacing: Look.m
        rowSpacing: Look.s
        Words { text: "Tag" }
        EntryField {
            id: tagKey
            objectName: "awsTagKey"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            mono: true
            Accessible.name: "Tag"
            onTextEdited: card.set("tag_key", text)
        }
        Words { text: "Value" }
        EntryField {
            id: tagValue
            objectName: "awsTagValue"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            mono: true
            placeholderText: "(any)"
            Accessible.name: "Value"
            Accessible.description: "Empty: any value"
            onTextEdited: card.set("tag_value", text)
        }
    }
    Flow {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: visible ? Look.m : 0
        visible: card.view.tagMissing || (card.draft.alarms === true && card.said.interval !== "")
        spacing: Look.m
        Words {
            objectName: "awsNoTag"
            visible: card.view.tagMissing
            text: "Set a tag to see alarms."
            color: Look.toneInk("attention")
        }
        Words {
            id: interval
            objectName: "awsInterval"
            visible: card.draft.alarms === true && text !== ""
            quiet: true
            text: card.said.interval
        }
    }

    // ---- costs ----
    SwitchRow {
        id: costs
        switchName: "awsCosts"
        label: "Unusual costs in the Inbox"
        heading: true
        labelName: "awsHeading-costs"
        onToggled: card.set("costs", checked)
        Binding { target: costs; property: "checked"; value: card.draft.costs === true; restoreMode: Binding.RestoreNone }
    }
    Flow {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        Layout.bottomMargin: Look.s
        visible: card.view.costs.length > 0 || card.view.costsIdle
        spacing: Look.m
        Words { text: "Check with" }
        Words {
            objectName: "awsCostsIdle"
            visible: card.view.costsIdle
            width: Math.min(implicitWidth, parent.width)
            wrapMode: Text.Wrap
            color: Look.toneInk("attention")
            text: "None of these profiles is on, so costs are not checked."
        }
    }
    Repeater {
        model: card.view.costs.length
        Tick {
            id: asked
            required property int index
            readonly property var info: card.view.costs[index] || ({ name: "", checked: false, last: false })
            objectName: "awsCostProfile-" + info.name
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.leftMargin: Look.l
            Layout.rightMargin: Look.l
            Layout.bottomMargin: Look.s
            text: info.name
            // The last one stays: with none chosen, all would be asked.
            enabled: !info.last
            Accessible.name: "Check costs with " + info.name
            onToggled: card.draft = app.connectors.awsWithCostProfile(card.draft, card.stored, info.name, checked)
            Binding { target: asked; property: "checked"; value: asked.info.checked; restoreMode: Binding.RestoreNone }
        }
    }
    Line {
        visible: card.view.costs.length > 0
        quiet: true
        text: "If you have a management account with cost monitors, choose only that one."
    }
    SettingRow {
        label: "From"
        below: true
        Words { text: "$"; Accessible.ignored: true }
        EntryField {
            id: amount
            objectName: "awsAmount"
            Layout.preferredWidth: Look.size(120)
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            Accessible.name: "From, in US dollars"
            Accessible.description: card.amountBad ? card.amountProblem : ""
            onTextEdited: {
                const read = app.connectors.awsAmount(text)
                card.amountBad = read === undefined
                if (card.amountBad) return
                card.amountShown = read
                card.set("cost_min_usd", read)
            }
        }
        Words {
            objectName: "awsAmountError"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            opacity: card.amountBad ? 1 : 0
            visible: card.amountBad
            wrapMode: Text.Wrap
            text: card.amountProblem
            color: Look.toneInk("bad")
            Accessible.role: Accessible.AlertMessage
            Accessible.name: text
        }
        Item { visible: !card.amountBad; Layout.fillWidth: true }
    }
    Line {
        objectName: "awsSchedule"
        visible: text !== ""
        Layout.bottomMargin: Look.s
        quiet: true
        text: card.said.schedule
    }
    Line {
        Layout.bottomMargin: Look.xs
        quiet: true
        text: "An account without a cost monitor finds nothing."
    }
    WebLink {
        objectName: "awsMonitors"
        Layout.leftMargin: Look.l
        Layout.bottomMargin: Look.m
        text: "Set up a cost monitor"
        onClicked: app.openWebLink("https://docs.aws.amazon.com/cost-management/latest/userguide/getting-started-ad.html")
    }
}
