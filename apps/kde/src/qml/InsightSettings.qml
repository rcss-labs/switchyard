import QtQuick
import QtQuick.Layouts

/// The settings of what is shown about agents: tool names, the question to AWS, names and colours of accounts.
Card {
    id: box
    title: "Environment and accounts"
    visible: app.toolbox.supported || app.account.supported
    readonly property var kinds: [{ id: "aws_account", label: "AWS account" }, { id: "kube_context", label: "Kubernetes context" }, { id: "github_login", label: "GitHub login" }]
    property var marks: []

    function draftFrom(settings) {
        return { toolbox_names: settings.toolbox_names || [], ask_aws_identity: settings.ask_aws_identity !== false,
                 account_marks: JSON.parse(JSON.stringify(settings.account_marks || [])) }
    }
    function names(text) { return text.split(/[\s,]+/).filter(n => n !== "") }
    function fill(draft) {
        // Not rewritten while it says the same: a comma just typed stays.
        if (JSON.stringify(names(toolNames.text)) !== JSON.stringify(draft.toolbox_names)) toolNames.text = draft.toolbox_names.join(", ")
        askAws.checked = draft.ask_aws_identity
        marks = JSON.parse(JSON.stringify(draft.account_marks))
    }
    function collect() { return { toolbox_names: names(toolNames.text), ask_aws_identity: askAws.checked, account_marks: marks } }
    function complete(mark) { return !!mark.value && !!mark.name }
    function change(index, field, value) {
        const next = JSON.parse(JSON.stringify(marks))
        next[index][field] = value
        marks = next
    }

    SettingRow {
        visible: app.toolbox.supported
        label: "More tools to ask for their version, by name"
        below: true
        EntryField { id: toolNames; objectName: "toolboxNames"; Layout.fillWidth: true; mono: true; placeholderText: "bazel, tofu"; Accessible.name: "More tools to ask for their version" }
    }
    SwitchRow {
        id: askAws
        switchName: "askAwsBox"
        visible: app.account.supported
        label: "Ask AWS which account an agent has"
        hint: "Sent once when an agent that has AWS starts or continues; it appears in that account's CloudTrail."
    }
    SettingRow {
        visible: app.account.supported
        label: "Names and colours of accounts"
        ActionButton {
            objectName: "markAdd"
            text: "Name an account"
            icon.name: "list-add"
            onClicked: box.marks = box.marks.concat([{ kind: "aws_account", value: "", name: "", colour: Brand.projectColorNames[0] }])
        }
    }
    Repeater {
        model: app.account.supported ? box.marks.length : 0
        ColumnLayout {
            id: line
            required property int index
            readonly property var mark: box.marks[index] || ({})
            Layout.fillWidth: true
            Layout.leftMargin: Look.l
            Layout.rightMargin: Look.l
            Layout.bottomMargin: Look.m
            spacing: Look.xs
            // Two rows of two when the card is narrow, so that every account wraps the same way.
            GridLayout {
                Layout.fillWidth: true
                columns: box.width >= Look.size(620) ? 5 : 3
                columnSpacing: Look.s
                rowSpacing: Look.s
                Dropdown {
                    objectName: "markKind_" + line.index
                    Layout.preferredWidth: Look.size(170)
                    textRole: "label"
                    model: box.kinds
                    currentIndex: Math.max(0, box.kinds.findIndex(k => k.id === line.mark.kind))
                    onActivated: (i) => box.change(line.index, "kind", box.kinds[i].id)
                    Accessible.name: "Kind of account"
                }
                EntryField {
                    objectName: "markValue_" + line.index
                    Layout.fillWidth: true; Layout.preferredWidth: 1; implicitWidth: 100
                    text: line.mark.value || ""
                    placeholderText: "Number, context or login"
                    Accessible.name: "Number, context or login"
                    onTextEdited: box.change(line.index, "value", text)
                }
                ActionButton {
                    objectName: "markRemove_" + line.index
                    Layout.column: box.width >= Look.size(620) ? 4 : 2
                    Layout.row: 0
                    kind: "ghost"
                    icon.name: "edit-delete-remove"
                    tip: "Remove this account"
                    onClicked: box.marks = box.marks.filter((m, i) => i !== line.index)
                }
                EntryField {
                    objectName: "markName_" + line.index
                    Layout.fillWidth: true; Layout.preferredWidth: 1; implicitWidth: 100
                    Layout.row: box.width >= Look.size(620) ? 0 : 1
                    Layout.column: box.width >= Look.size(620) ? 2 : 1
                    text: line.mark.name || ""
                    placeholderText: "Name, like production"
                    Accessible.name: "Name"
                    onTextEdited: box.change(line.index, "name", text)
                }
                Dropdown {
                    objectName: "markColour_" + line.index
                    Layout.row: box.width >= Look.size(620) ? 0 : 1
                    Layout.column: box.width >= Look.size(620) ? 3 : 0
                    Layout.preferredWidth: box.width >= Look.size(620) ? Look.size(110) : Look.size(170)
                    model: Brand.projectColorNames
                    currentIndex: Math.max(0, Brand.projectColorNames.indexOf(line.mark.colour))
                    onActivated: (i) => box.change(line.index, "colour", Brand.projectColorNames[i])
                    Accessible.name: "Colour"
                }
            }
            Words {
                objectName: "markIncomplete_" + line.index
                visible: !box.complete(line.mark)
                small: true
                color: Look.toneInk("attention")
                text: "Incomplete: an account needs its number, context or login, and a name."
                Layout.fillWidth: true
                wrapMode: Text.Wrap
            }
        }
    }
}
