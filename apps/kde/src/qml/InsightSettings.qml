import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The settings of what is shown about agents: tool names, the question to AWS, names and colours of accounts.
Panel {
    id: box
    title: "Environment and accounts"
    visible: app.toolbox.supported || app.account.supported
    readonly property var kinds: [{ id: "aws_account", label: "AWS account" }, { id: "kube_context", label: "Kubernetes context" }, { id: "github_login", label: "GitHub login" }]
    property var marks: []

    function fill(settings) {
        toolNames.text = (settings.toolbox_names || []).join(", ")
        askAws.checked = settings.ask_aws_identity !== false
        marks = JSON.parse(JSON.stringify(settings.account_marks || []))
    }
    function collect() {
        return Object.assign({},
            app.toolbox.supported ? { toolbox_names: toolNames.text.split(/[\s,]+/).filter(n => n !== "") } : {},
            app.account.supported ? { ask_aws_identity: askAws.checked, account_marks: marks.filter(m => m.value !== "" && m.name !== "") } : {})
    }
    function change(index, field, value) {
        const next = JSON.parse(JSON.stringify(marks))
        next[index][field] = value
        marks = next
    }

    QQC2.Label { visible: app.toolbox.supported; text: "More tools to ask for their version, by name:" }
    QQC2.TextField { id: toolNames; objectName: "toolboxNames"; visible: app.toolbox.supported; Layout.fillWidth: true; font.family: "monospace"; placeholderText: "bazel, tofu" }

    QQC2.CheckBox { id: askAws; objectName: "askAwsBox"; visible: app.account.supported; text: "Ask AWS which account an agent has" }
    PlainLine { visible: app.account.supported; Layout.fillWidth: true; opacity: 0.8; text: "Sent once when an agent that has AWS starts or continues; it appears in that account's CloudTrail." }
    QQC2.Label { visible: app.account.supported; text: "Names and colours of accounts:" }
    Repeater {
        model: app.account.supported ? box.marks.length : 0
        Flow {
            id: line
            required property int index
            readonly property var mark: box.marks[index] || ({})
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            QQC2.ComboBox {
                objectName: "markKind_" + line.index
                textRole: "label"
                model: box.kinds
                currentIndex: Math.max(0, box.kinds.findIndex(k => k.id === line.mark.kind))
                onActivated: (i) => box.change(line.index, "kind", box.kinds[i].id)
            }
            QQC2.TextField { objectName: "markValue_" + line.index; text: line.mark.value || ""; placeholderText: "Number, context or login"; onTextEdited: box.change(line.index, "value", text) }
            QQC2.TextField { objectName: "markName_" + line.index; text: line.mark.name || ""; placeholderText: "Name, like production"; onTextEdited: box.change(line.index, "name", text) }
            QQC2.ComboBox {
                objectName: "markColour_" + line.index
                model: Brand.projectColorNames
                currentIndex: Math.max(0, Brand.projectColorNames.indexOf(line.mark.colour))
                onActivated: (i) => box.change(line.index, "colour", Brand.projectColorNames[i])
            }
            QQC2.ToolButton {
                objectName: "markRemove_" + line.index
                icon.name: "edit-delete-remove"
                text: "Remove"
                display: QQC2.AbstractButton.IconOnly
                onClicked: box.marks = box.marks.filter((m, i) => i !== line.index)
            }
        }
    }
    QQC2.Button {
        objectName: "markAdd"
        visible: app.account.supported
        text: "Name an account"
        icon.name: "list-add"
        onClicked: box.marks = box.marks.concat([{ kind: "aws_account", value: "", name: "", colour: Brand.projectColorNames[0] }])
    }
}
