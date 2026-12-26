import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// Settings: what Switchyard sends to a collector of the owner (docs/api.md, "Telemetry"). The status is asked for only
/// while this page is shown.
SettingsPane {
    id: pane
    objectName: "telemetryPane"
    title: "Telemetry"
    heading: "Telemetry"
    sub: "Switchyard sends figures about your agents to a collector of yours. Nothing is sent to us."
    saveName: "telemetrySave"

    readonly property var status: app.telemetry.view
    readonly property var stored: app.settings.telemetry || ({})
    property string ownClaude: "auto"
    property string ownCodex: "auto"
    /// What the save that is on its way sent.
    property var sent: null
    /// Core's sentence about the address it did not take.
    property string refused: ""
    /// The same, while the switch is being saved off without that address.
    property string keptOff: ""
    readonly property string savedOnly: "Test and the preview use what is saved."

    draftFrom: (settings) => {
        const t = settings.telemetry || {}, names = t.names || {}, own = t.own || {}
        return {
            on: t.on === true,
            endpoint: typeof t.endpoint === "string" ? t.endpoint : "http://localhost:4318",
            agents: names.agents === true,
            repositories: names.repositories === true,
            hosts: names.hosts === true,
            custom_tools: names.custom_tools === true,
            claude: own.claude || "auto",
            codex: own.codex || "auto"
        }
    }
    fill: (draft) => {
        sending.checked = draft.on
        // A field that already says so is left alone: writing it again would move the cursor.
        if (address.text !== draft.endpoint) address.text = draft.endpoint
        agentNames.checked = draft.agents
        repositoryNames.checked = draft.repositories
        hostNames.checked = draft.hosts
        toolNames.checked = draft.custom_tools
        ownClaude = draft.claude
        ownCodex = draft.codex
    }
    collect: () => ({
        on: sending.checked,
        endpoint: address.text,
        agents: agentNames.checked,
        repositories: repositoryNames.checked,
        hosts: hostNames.checked,
        custom_tools: toolNames.checked,
        claude: ownClaude,
        codex: ownCodex
    })
    // Not through `app.saveSettings`, which sends all settings: this page sends its own key alone. Core replaces the
    // whole of it, so it is read again first and only what was changed here goes over what is stored by now.
    function store() {
        saving = true
        refused = ""
        keptOff = ""
        error = ""
        app.telemetry.readSettings()
    }
    function send() {
        const now = draftFrom(app.settings)
        sent = app.rebasedSettings(collect(), shownAs, now)
        fill(sent)
        shownAs = now
        put()
    }
    function put() {
        app.telemetry.save(Object.assign({}, stored, {
            on: sent.on,
            endpoint: sent.endpoint,
            names: Object.assign({}, stored.names, { agents: sent.agents, repositories: sent.repositories, hosts: sent.hosts, custom_tools: sent.custom_tools }),
            own: Object.assign({}, stored.own, { claude: sent.claude, codex: sent.codex })
        }))
    }
    Connections {
        target: app.telemetry
        function onRead(ok, message) {
            if (ok) return pane.send()
            pane.saving = false
            pane.error = message
        }
        function onAnswered(ok, message, invalid) {
            // An address that Core does not take must not keep telemetry on: a save that switches it off does so with
            // the stored one.
            if (!ok && invalid && pane.shownAs.on && !pane.sent.on && pane.sent.endpoint !== pane.shownAs.endpoint) {
                pane.keptOff = message
                pane.sent = Object.assign({}, pane.sent, { endpoint: pane.shownAs.endpoint })
                pane.put()
                return
            }
            pane.saving = false
            if (!ok) {
                pane.refused = invalid ? message : ""
                pane.error = invalid ? "Not saved. See the address." : message
                return
            }
            // What was typed while it was on its way stays; the rest shows what Core stored.
            pane.shownAs = pane.sent
            pane.load()
            if (pane.keptOff === "") return
            pane.refused = pane.keptOff
            pane.error = "Switched off. The address was not saved."
        }
    }
    onDiscardRequested: refused = ""

    readonly property bool looking: visible && app.windowShown
    onLookingChanged: app.telemetry.setShown(looking)
    Component.onCompleted: { load(); app.telemetry.setShown(looking) }
    Component.onDestruction: app.telemetry.setShown(false)
    Connections { target: app; function onSettingsChanged() { pane.load() } }

    component Name: SwitchRow {
        property string key
        switchName: "telemetryNames-" + key
    }
    /// One tool: what Core found, and the owner's word over it. `own` is empty for a kind without one.
    component Tool: SettingRow {
        id: tool
        property string agent
        property var found: ({})
        property string own: ""
        property string kept: ""
        signal picked(string word)
        hint: found.says || ""
        hintName: "telemetryToolSays-" + agent
        more: Words {
            objectName: "telemetryToolLeaves-" + tool.agent
            visible: text !== ""
            text: tool.found.leaves || ""
            font.pixelSize: Look.size(13)
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Loader {
            active: tool.own !== ""
            visible: active
            sourceComponent: Dropdown {
                id: choice
                objectName: "telemetryOwn-" + tool.agent
                readonly property var words: [{ id: "auto", label: "By itself" }, { id: "send", label: "Send anyway" }, { id: "leave", label: "Leave out" }]
                // A word of a newer Core stays on the list, as it came.
                model: words.some(w => w.id === tool.kept) ? words : words.concat([{ id: tool.kept, label: app.plainText(tool.kept) }])
                textRole: "label"
                function follow() { currentIndex = Qt.binding(() => model.findIndex(w => w.id === tool.own)) }
                onModelChanged: follow()
                Component.onCompleted: follow()
                onActivated: (index) => { tool.picked(model[index].id); follow() }
                Accessible.name: tool.label + ": its own telemetry"
            }
        }
    }

    Card {
        SwitchRow {
            id: sending
            switchName: "telemetrySwitch"
            label: "Send telemetry"
            hint: "Every 60 seconds, to the address below."
        }
        SettingRow {
            label: "Address"
            hint: "A collector with Grafana on this computer: docs/telemetry.md"
            below: true
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Look.xs
                EntryField {
                    id: address
                    objectName: "telemetryAddress"
                    Layout.fillWidth: true
                    mono: true
                    Accessible.name: "Address of the collector"
                    Accessible.description: pane.refused
                    onTextChanged: if (pane.refused !== "") { pane.refused = ""; pane.error = "" }
                }
                Words {
                    objectName: "telemetryAddressProblem"
                    visible: text !== ""
                    text: pane.refused
                    color: Look.toneInk("bad")
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                    Accessible.role: Accessible.AlertMessage
                    Accessible.name: text
                }
            }
        }
    }

    Card {
        title: "Names"
        note: "Without them: times, states, models. Tokens and cost never carry a name: they are by tool and model."
        Name { id: agentNames; key: "agents"; label: "Names of agents"; hint: "Often the title of a ticket." }
        Name { id: repositoryNames; key: "repositories"; label: "Repositories"; hint: "The name of the folder, not its path." }
        Name { id: hostNames; key: "hosts"; label: "Computers"; hint: "The names of your hosts." }
        Name { id: toolNames; key: "custom_tools"; label: "Custom tools and subagent types"; hint: "Those that are not built in." }
    }

    Card {
        title: "The tools' own telemetry"
        note: "What a tool sends itself is left out, unless you choose otherwise. On hosts Switchyard could not look."
        Tool { label: "Claude Code"; agent: "claude"; found: pane.status.claude; own: pane.ownClaude; kept: (pane.stored.own || {}).claude || "auto"; onPicked: (word) => pane.ownClaude = word }
        Tool { label: "Codex"; agent: "codex"; found: pane.status.codex; own: pane.ownCodex; kept: (pane.stored.own || {}).codex || "auto"; onPicked: (word) => pane.ownCodex = word }
        Repeater {
            model: pane.status.others
            Tool { required property var modelData; label: modelData.agent; agent: modelData.agent; found: modelData }
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Look.s
        Flow {
            Layout.fillWidth: true
            spacing: Look.s
            ActionButton {
                objectName: "telemetryTest"
                text: pane.status.testing ? "Testing\u2026" : "Test"
                enabled: !pane.status.testing
                onClicked: app.telemetry.test()
            }
            ActionButton {
                objectName: "telemetryShow"
                text: "Show what would be sent"
                onClicked: { app.telemetry.showPreview(); preview.open() }
            }
        }
        Words {
            objectName: "telemetryUnsaved"
            visible: pane.dirty
            text: pane.savedOnly
            quiet: true
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Words {
            objectName: "telemetryAnswer"
            visible: text !== ""
            text: pane.status.answer
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Words {
            objectName: "telemetryState"
            visible: text !== ""
            text: pane.status.line
            quiet: true
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Words {
            objectName: "telemetryProblem"
            visible: text !== ""
            text: pane.status.problem
            color: Look.toneInk(pane.status.state === "ok" ? "" : "bad")
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Words {
            objectName: "telemetryStatusError"
            visible: pane.status.error !== ""
            text: "Could not read the status: " + pane.status.error
            color: Look.toneInk("bad")
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Words {
            objectName: "telemetryWithoutNames"
            visible: pane.status.withoutNames
            text: "The request was too large, so the names of agents were left out."
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
    }

    SyDialog {
        id: preview
        objectName: "telemetryPreview"
        title: "What would be sent"
        preferredWidth: Look.size(720)
        readonly property var built: app.telemetry.preview

        Words {
            text: preview.built.building ? "Building\u2026" : preview.built.error !== "" ? preview.built.error
                : "Nothing was sent. This is the next request, to " + preview.built.path + " at your address:"
            color: preview.built.error !== "" ? Look.toneInk("bad") : Look.ink
            wrapMode: Text.Wrap
        }
        Words {
            objectName: "telemetryPreviewUnsaved"
            visible: pane.dirty
            text: pane.savedOnly
            quiet: true
            wrapMode: Text.Wrap
        }
        // An area of its own with a fixed height: the sentences and the buttons stay where they are.
        Flickable {
            objectName: "telemetryPreviewScroll"
            readonly property bool scrollsItself: true
            visible: preview.built.body !== ""
            Layout.preferredHeight: Math.max(Look.size(120), Math.min(Look.size(360), (preview.parent ? preview.parent.height : 640) - Look.size(340)))
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
            QQC2.TextArea.flickable: QQC2.TextArea {
                objectName: "telemetryPreviewBody"
                text: preview.built.body
                textFormat: TextEdit.PlainText
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.WrapAnywhere
                font.family: "monospace"
                font.pixelSize: Look.size(13)
                Accessible.name: "The request that would be sent"
                onTextChanged: cursorPosition = 0
            }
        }
        Words {
            objectName: "telemetryPreviewCut"
            visible: preview.built.cut === true
            text: "Only the start is shown here. Copy takes all of it."
            wrapMode: Text.Wrap
        }

        footer: DialogButtons {
            objectName: "telemetryPreview"
            acceptText: "Copy"
            cancelText: "Close"
            acceptName: "telemetryPreviewCopy"
            acceptEnabled: preview.built.body !== ""
            enterSubmits: false
            onAccepted: app.telemetry.copyPreview()
            onRejected: preview.close()
        }
    }
}
