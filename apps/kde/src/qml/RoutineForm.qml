import QtQuick
import QtQuick.Layouts

/// A routine to add or change. What it holds is `held`; app.routines says why it cannot be saved and what is sent.
SyDialog {
    id: form
    objectName: "routineForm"
    property var held: ({})
    property var timeRows: []
    property bool busy: false
    property int pending: 0
    readonly property var days: ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
    readonly property var kinds: [{ wire: "", name: "The default agent" }].concat((app.agentKinds || []).filter(k => k.wire !== "opencode" || k.wire === held.agent))
    readonly property var hostChoices: app.hostNames.concat(held.host && app.hostNames.indexOf(held.host) < 0 ? [held.host] : [])
    readonly property string agentWire: held.agent || app.settings.default_agent || "claude"
    readonly property var kind: app.kindByWire[agentWire] || ({ name: agentWire, abilities: {} })
    readonly property bool canRemote: kind.abilities.remote_control === true
    readonly property bool remote: (held.host || "local") !== "local"
    readonly property var choices: app.connections.revision >= 0 && app.routines.loaded ? app.routines.choices(held.connections || [], remote) : []
    readonly property string problem: held.name !== undefined ? app.routines.problem(held) : ""

    preferredWidth: Look.size(600)
    title: held.id ? "Edit routine" : "New routine"

    function put(key, value) {
        if (held[key] === value) return
        const next = Object.assign({}, held)
        next[key] = value
        held = next
    }
    function edit(id) {
        const draft = app.routines.draft(id)
        busy = false
        pending = 0
        buttons.error = ""
        held = draft
        timeRows = Array.from(draft.times)
        nameField.text = draft.name
        prompt.text = draft.prompt
        date.text = draft.date
        time.text = draft.time
        repo.show(draft.repoPath)
        base.text = draft.baseBranch
        folder.text = draft.folder
        agent.currentIndex = Math.max(0, kinds.findIndex(k => k.wire === draft.agent))
        host.currentIndex = Math.max(0, hostChoices.indexOf(draft.host))
        open()
    }
    function send() {
        if (busy || problem !== "") return
        busy = true
        buttons.error = ""
        pending = app.routines.newSave()
        app.routines.save(pending, held)
    }
    onClosed: { busy = false; pending = 0 }

    property Connections answers: Connections {
        target: app.routines
        enabled: form.busy
        function onSaved(number) { if (number === form.pending) form.close() }
        function onRefused(number, message) {
            if (number !== form.pending) return
            form.busy = false
            buttons.error = app.plainText(message)
        }
    }

    component Note: Words { Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; small: true }

    LabeledField {
        label: "Name"
        EntryField { id: nameField; objectName: "routineFormName"; Layout.fillWidth: true; Accessible.name: "Name"; onTextChanged: form.put("name", text) }
    }
    LabeledField {
        label: "Prompt"
        EntryArea { id: prompt; objectName: "routineFormPrompt"; Layout.fillWidth: true; area.Accessible.name: "Prompt"; onTextChanged: form.put("prompt", text) }
    }
    LabeledField {
        label: "Schedule"
        Segments {
            prefix: "routineSchedule-"
            options: [{ id: "weekly", label: "Weekly" }, { id: "once", label: "Once" }]
            current: form.held.repeats === false ? "once" : "weekly"
            onPicked: (id) => form.put("repeats", id === "weekly")
        }
        ColumnLayout {
            visible: form.held.repeats !== false
            Layout.fillWidth: true
            spacing: Look.s
            Flow {
                Layout.fillWidth: true
                spacing: Look.m
                Accessible.role: Accessible.Grouping
                Accessible.name: "Days"
                Repeater {
                    model: form.days
                    Tick {
                        id: day
                        required property string modelData
                        objectName: "routineDay-" + modelData
                        text: modelData.charAt(0).toUpperCase() + modelData.slice(1)
                        checked: (form.held.weekdays || []).indexOf(modelData) >= 0
                        onClicked: {
                            const chosen = (form.held.weekdays || []).filter(d => d !== modelData)
                            if (checked) chosen.push(modelData)
                            form.put("weekdays", chosen)
                            checked = Qt.binding(() => (form.held.weekdays || []).indexOf(day.modelData) >= 0)
                        }
                    }
                }
            }
            Repeater {
                model: form.timeRows
                RowLayout {
                    id: line
                    required property int index
                    spacing: Look.s
                    EntryField {
                        objectName: "routineTime-" + line.index
                        Layout.preferredWidth: Look.size(100)
                        mono: true
                        placeholderText: "09:00"
                        text: form.timeRows[line.index] || ""
                        Accessible.name: "Time"
                        onTextEdited: {
                            const times = Array.from(form.held.times)
                            times[line.index] = text
                            form.put("times", times)
                        }
                    }
                    ActionButton {
                        visible: form.timeRows.length > 1
                        text: "Remove"
                        Accessible.name: "Remove the time " + ((form.held.times || [])[line.index] || "")
                        onClicked: {
                            const times = Array.from(form.held.times)
                            times.splice(line.index, 1)
                            form.put("times", times)
                            form.timeRows = times
                        }
                    }
                }
            }
            ActionButton {
                objectName: "routineTimeAdd"
                text: "Add a time"
                onClicked: {
                    const times = Array.from(form.held.times).concat("17:00")
                    form.put("times", times)
                    form.timeRows = times
                }
            }
        }
        RowLayout {
            visible: form.held.repeats === false
            spacing: Look.s
            EntryField { id: date; objectName: "routineDate"; Layout.preferredWidth: Look.size(140); mono: true; placeholderText: "2027-01-04"; Accessible.name: "Date"; onTextChanged: form.put("date", text) }
            EntryField { id: time; objectName: "routineOnceTime"; Layout.preferredWidth: Look.size(100); mono: true; placeholderText: "09:00"; Accessible.name: "Time"; onTextChanged: form.put("time", text) }
        }
    }
    LabeledField {
        label: "Agent"
        Dropdown {
            id: agent
            objectName: "routineAgent"
            Layout.fillWidth: true
            Accessible.name: "Agent"
            model: form.kinds.map(k => k.name)
            // A list that is replaced starts at its first entry again.
            onModelChanged: currentIndex = Math.max(0, form.kinds.findIndex(k => k.wire === form.held.agent))
            onActivated: (index) => form.put("agent", form.kinds[index].wire)
        }
    }
    LabeledField {
        label: "Where it works"
        Segments {
            prefix: "routinePlace-"
            options: [{ id: "worktree", label: "Repo + worktree" }, { id: "folder", label: "Existing folder" }, { id: "own", label: "A folder of its own" }]
            current: form.held.place || "own"
            onPicked: (id) => form.put("place", id)
        }
        RowLayout {
            visible: form.held.place === "worktree"
            spacing: Look.s
            EditableDropdown {
                id: repo
                objectName: "routineRepo"
                Layout.fillWidth: true
                Accessible.name: "Repo"
                model: app.repos.map(r => r.path)
                // Only the owner changes it: a change of the list must not put another repository in its place.
                function show(path) {
                    currentIndex = model.indexOf(path)
                    editText = path || ""
                }
                onModelChanged: show(form.held.repoPath)
                onActivated: (index) => {
                    const path = textAt(index)
                    editText = path
                    form.put("repoPath", path)
                }
                Connections {
                    target: repo.contentItem
                    function onTextEdited() { form.put("repoPath", repo.contentItem.text) }
                }
            }
            FolderButton { what: "repository"; onChosen: (path) => { repo.show(path); form.put("repoPath", path) } }
        }
        EntryField {
            id: base
            objectName: "routineBase"
            visible: form.held.place === "worktree"
            Layout.fillWidth: true
            mono: true
            readonly property var known: app.repos.find(r => r.path === form.held.repoPath)
            placeholderText: "Base branch: " + (known ? known.default_base_branch : "main")
            Accessible.name: "Base branch"
            onTextChanged: form.put("baseBranch", text)
        }
        RowLayout {
            visible: form.held.place === "folder"
            spacing: Look.s
            EntryField { id: folder; objectName: "routineFolder"; Layout.fillWidth: true; mono: true; placeholderText: "/path/to/folder"; Accessible.name: "Folder"; onTextChanged: form.put("folder", text) }
            FolderButton { what: "folder the agent works in"; onChosen: (path) => folder.text = path }
        }
        Note { visible: form.held.place === "own"; text: "The same folder for each run, under your scratch folders." }
    }
    LabeledField {
        label: "Host"
        Dropdown {
            id: host
            objectName: "routineHost"
            Layout.fillWidth: true
            Accessible.name: "Host"
            model: form.hostChoices.map(h => app.hostNames.indexOf(h) < 0 ? h + " (not found)" : h)
            onModelChanged: currentIndex = Math.max(0, form.hostChoices.indexOf(form.held.host))
            onActivated: (index) => form.put("host", form.hostChoices[index])
        }
    }
    LabeledField {
        objectName: "routineConnections"
        visible: app.connections.supported
        label: "Connections"
        Note { visible: app.routines.loaded && form.choices.length === 0; text: "None saved yet. Add them in Settings, Connections." }
        Repeater {
            model: form.choices.length
            ColumnLayout {
                id: offer
                required property int index
                readonly property var choice: form.choices[index] || ({})
                Layout.fillWidth: true
                spacing: 0
                Tick {
                    objectName: "routineConnection-" + (offer.choice.id || "")
                    text: offer.choice.label || ""
                    checked: offer.choice.checked === true
                    enabled: offer.choice.blocked !== true
                    Accessible.description: offer.choice.note || ""
                    onClicked: {
                        form.put("connections", app.routines.toggled(form.held.connections, offer.choice.id))
                        checked = Qt.binding(() => offer.choice.checked === true)
                    }
                }
                Note { visible: text !== ""; text: offer.choice.note || "" }
            }
        }
        Note { visible: form.remote; text: "Connections work only for a routine on this computer." }
        Note { text: "A changed choice counts from the next run. The earlier run's agent loses its access when the next one begins." }
    }
    RowLayout {
        visible: app.settings.remote_control !== undefined
        Layout.fillWidth: true
        spacing: Look.m
        Toggle {
            id: remoteSwitch
            objectName: "routineRemote"
            Layout.alignment: Qt.AlignTop
            enabled: form.canRemote
            opacity: enabled ? 1 : 0.45
            readonly property bool wanted: form.canRemote && (form.held.remoteControl !== undefined ? form.held.remoteControl : app.settings.remote_control !== false)
            checked: wanted
            Accessible.name: "Remote control"
            onClicked: {
                form.put("remoteControl", checked)
                checked = Qt.binding(() => remoteSwitch.wanted)
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Look.xs
            Words { text: "Remote control"; font.weight: Font.Medium }
            Note {
                text: form.canRemote ? "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
                                     : form.kind.name + " cannot do this for a single agent yet."
            }
        }
    }
    Note { objectName: "routineFormPromise"; text: "The routine's agent runs as you. yard reaches only what you choose here; this computer's own ssh is not limited. The agent's own permissions may ask, then the run waits for you." }

    footer: DialogButtons {
        id: buttons
        objectName: "routineFormButtons"
        acceptText: "Save"
        acceptEnabled: form.problem === ""
        busy: form.busy
        onRejected: form.close()
        onAccepted: form.send()
        leading: [ Words { objectName: "routineFormProblem"; quiet: true; text: form.problem } ]
    }
}
