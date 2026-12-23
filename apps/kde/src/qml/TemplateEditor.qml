import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Every field of one template. What is written here is a draft in app.templates until it is saved.
ColumnLayout {
    id: editor
    property string key: ""
    /// The values shown; a copy, so that typing does not rebuild the fields.
    property var values: ({})
    property bool filling: false
    readonly property var preview: app.templates.preview(values.first_prompt || "")
    spacing: Kirigami.Units.largeSpacing

    function set(field, value) {
        if (filling || key === "") return
        app.templates.edit(key, field, value)
    }
    function show(field, text) { if (field.text !== text) field.text = text }
    function fill() {
        filling = true
        values = app.templates.get(key)
        show(name, values.name || "")
        agent.currentIndex = Math.max(0, ["", "claude", "codex"].indexOf(values.agent || ""))
        host.currentIndex = Math.max(0, host.paths.indexOf(values.host || ""))
        workspace.currentIndex = Math.max(0, ["worktree", "folder", "scratch"].indexOf(values.workspace || "worktree"))
        if (repo.editText !== (values.repo_path || "")) repo.editText = values.repo_path || ""
        show(base, values.base_branch || "")
        show(pattern, values.branch_pattern || "")
        remote.currentIndex = values.remote_control === undefined ? 0 : values.remote_control ? 1 : 2
        show(message, values.first_prompt || "")
        filling = false
    }
    onKeyChanged: fill()
    Component.onCompleted: fill()
    Connections { target: app.templates; function onChanged() { editor.fill() } }

    Kirigami.FormLayout {
        Layout.fillWidth: true
        QQC2.TextField {
            id: name
            objectName: "templateName"
            Kirigami.FormData.label: "Name:"
            Layout.fillWidth: true
            maximumLength: 100
            placeholderText: "Fix a ticket"
            onTextChanged: editor.set("name", text)
        }
        Row {
            Kirigami.FormData.label: "Colour:"
            spacing: Kirigami.Units.smallSpacing * 2
            Repeater {
                model: Brand.projectColorNames
                QQC2.AbstractButton {
                    id: swatch
                    required property string modelData
                    objectName: "templateColor_" + modelData
                    implicitWidth: Kirigami.Units.gridUnit * 1.1
                    implicitHeight: implicitWidth
                    activeFocusOnTab: true
                    Accessible.name: modelData
                    Accessible.checked: (editor.values.color || "grey") === modelData
                    onClicked: editor.set("color", modelData)
                    background: Rectangle {
                        radius: width / 2
                        color: Brand.projectColor(swatch.modelData)
                        border.width: (editor.values.color || "grey") === swatch.modelData || swatch.visualFocus ? 2 : 0
                        border.color: Kirigami.Theme.textColor
                    }
                }
            }
        }
        QQC2.ComboBox {
            id: agent
            Kirigami.FormData.label: "Agent:"
            model: ["Default agent", "Claude Code", "Codex"]
            onActivated: editor.set("agent", ["", "claude", "codex"][currentIndex])
        }
        QQC2.ComboBox {
            id: host
            Kirigami.FormData.label: "Computer:"
            // A computer that is gone stays in the list, so that the template says what it says.
            readonly property var paths: [""].concat(app.hostNames.filter(h => h !== "local"))
                .concat(editor.values.host && app.hostNames.indexOf(editor.values.host) < 0 ? [editor.values.host] : [])
            model: paths.map(h => h === "" ? "This computer" : app.hostNames.indexOf(h) < 0 ? h + " (not found)" : h)
            onActivated: editor.set("host", paths[currentIndex])
        }
        QQC2.ComboBox {
            id: workspace
            Kirigami.FormData.label: "Workspace:"
            model: ["Repo + new worktree", "Existing folder", "Scratch folder"]
            onActivated: editor.set("workspace", ["worktree", "folder", "scratch"][currentIndex])
        }
        QQC2.ComboBox {
            id: repo
            objectName: "templateRepo"
            visible: workspace.currentIndex !== 2
            Kirigami.FormData.label: workspace.currentIndex === 1 ? "Folder:" : "Repository:"
            Layout.fillWidth: true
            implicitWidth: Kirigami.Units.gridUnit * 20
            editable: true
            model: app.repos.map(r => r.path)
            // Only what the owner chooses or types: a list that arrives puts its first entry into the box by itself.
            onActivated: editor.set("repo_path", currentText)
            onModelChanged: editor.fill()
            Connections { target: repo.contentItem; function onTextEdited() { editor.set("repo_path", repo.editText) } }
        }
        QQC2.TextField {
            id: base
            visible: workspace.currentIndex === 0
            Kirigami.FormData.label: "Base branch:"
            Layout.fillWidth: true
            font.family: "monospace"
            placeholderText: "As the repository says"
            onTextChanged: editor.set("base_branch", text)
        }
        QQC2.TextField {
            id: pattern
            objectName: "templatePattern"
            visible: workspace.currentIndex === 0
            Kirigami.FormData.label: "Branch pattern:"
            Layout.fillWidth: true
            font.family: "monospace"
            placeholderText: "fix/{ticket}-{title}"
            onTextChanged: editor.set("branch_pattern", text)
        }
        QQC2.ComboBox {
            id: remote
            Kirigami.FormData.label: "Remote control:"
            model: ["As in Settings", "On", "Off"]
            onActivated: editor.set("remote_control", currentIndex === 0 ? "" : currentIndex === 1)
        }
    }
    QQC2.Label { text: "First message"; font.bold: true }
    TextBlock {
        id: message
        objectName: "templateMessage"
        Layout.fillWidth: true
        rows: 8
        placeholderText: "Write what the agent should do. {a word} in braces is a blank to fill in."
        onTextChanged: editor.set("first_prompt", text)
    }
    Flow {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        visible: editor.preview.blanks !== undefined && editor.preview.blanks.length > 0
        QQC2.Label { text: "Blanks"; opacity: 0.65; font: Kirigami.Theme.smallFont; height: Kirigami.Units.gridUnit * 1.2; verticalAlignment: Text.AlignVCenter }
        Repeater {
            model: editor.preview.blanks || []
            ToneChip {
                required property string modelData
                objectName: "templateChip"
                text: modelData
                tone: "attention"
            }
        }
    }
    QQC2.Label { visible: message.text !== ""; text: "Preview with sample values"; opacity: 0.65; font: Kirigami.Theme.smallFont }
    Rectangle {
        visible: message.text !== ""
        Layout.fillWidth: true
        implicitHeight: shown.implicitHeight + Kirigami.Units.largeSpacing * 2
        radius: Kirigami.Units.cornerRadius
        color: Qt.alpha(Kirigami.Theme.textColor, 0.045)
        Text {
            id: shown
            objectName: "templatePreview"
            x: Kirigami.Units.largeSpacing
            y: Kirigami.Units.largeSpacing
            width: parent.width - Kirigami.Units.largeSpacing * 2
            textFormat: Text.RichText // made of escaped text by app.templates
            wrapMode: Text.Wrap
            color: Kirigami.Theme.textColor
            text: editor.preview.html || ""
        }
    }
}
