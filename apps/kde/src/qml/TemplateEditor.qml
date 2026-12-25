import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// Every field of one template. What is written here is a draft in app.templates until it is saved.
ColumnLayout {
    id: editor
    property string key: ""
    /// The values shown; a copy, so that typing does not rebuild the fields.
    property var values: ({})
    property bool filling: false
    readonly property var preview: app.templates.preview(values.first_prompt || "")
    spacing: Look.m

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

    /// The path is on this computer, so it can be chosen.
    readonly property bool local: !host.paths[host.currentIndex]

    Labeled {
        label: "Name"
        EntryField {
            id: name
            objectName: "templateName"
            Layout.fillWidth: true
            maximumLength: 100
            placeholderText: "Fix a ticket"
            Accessible.name: "Name"
            onTextChanged: editor.set("name", text)
        }
    }
    Labeled {
        label: "Colour"
        Repeater {
            model: Brand.projectColorNames
            QQC2.AbstractButton {
                id: swatch
                required property string modelData
                objectName: "templateColor_" + modelData
                implicitWidth: Look.size(22)
                implicitHeight: implicitWidth
                activeFocusOnTab: true
                Accessible.name: modelData
                Accessible.checked: (editor.values.color || "grey") === modelData
                onClicked: editor.set("color", modelData)
                background: Rectangle {
                    radius: width / 2
                    color: Brand.projectColor(swatch.modelData)
                    border.width: (editor.values.color || "grey") === swatch.modelData || swatch.visualFocus ? 2 : 0
                    border.color: swatch.visualFocus ? Look.focus : Look.ink
                }
            }
        }
    }
    Labeled {
        label: "Agent"
        Dropdown {
            id: agent
            Layout.fillWidth: true
            model: ["Default agent", "Claude Code", "Codex"]
            Accessible.name: "Agent"
            onActivated: editor.set("agent", ["", "claude", "codex"][currentIndex])
        }
    }
    Labeled {
        label: "Computer"
        Dropdown {
            id: host
            Layout.fillWidth: true
            Accessible.name: "Computer"
            // A computer that is gone stays in the list, so that the template says what it says.
            readonly property var paths: [""].concat(app.hostNames.filter(h => h !== "local"))
                .concat(editor.values.host && app.hostNames.indexOf(editor.values.host) < 0 ? [editor.values.host] : [])
            model: paths.map(h => h === "" ? "This computer" : app.hostNames.indexOf(h) < 0 ? h + " (not found)" : h)
            onActivated: editor.set("host", paths[currentIndex])
        }
    }
    Labeled {
        label: "Workspace"
        Dropdown {
            id: workspace
            Layout.fillWidth: true
            model: ["Repo + new worktree", "Existing folder", "Scratch folder"]
            Accessible.name: "Workspace"
            onActivated: editor.set("workspace", ["worktree", "folder", "scratch"][currentIndex])
        }
    }
    Labeled {
        label: workspace.currentIndex === 1 ? "Folder" : "Repository"
        visible: workspace.currentIndex !== 2
        QQC2.ComboBox {
            id: repo
            objectName: "templateRepo"
            Layout.fillWidth: true
            implicitWidth: Look.size(200)
            editable: true
            model: app.repos.map(r => r.path)
            Accessible.name: workspace.currentIndex === 1 ? "Folder" : "Repository"
            // Only what the owner chooses or types: a list that arrives puts its first entry into the box by itself.
            onActivated: editor.set("repo_path", currentText)
            onModelChanged: editor.fill()
            Connections { target: repo.contentItem; function onTextEdited() { editor.set("repo_path", repo.editText) } }
        }
        FolderButton {
            objectName: "templateRepoChoose"
            visible: editor.local
            what: workspace.currentIndex === 1 ? "folder" : "repository"
            onChosen: (path) => { repo.editText = path; editor.set("repo_path", path) }
        }
    }
    Labeled {
        label: "Base branch"
        visible: workspace.currentIndex === 0
        EntryField {
            id: base
            Layout.fillWidth: true
            mono: true
            placeholderText: "As the repository says"
            Accessible.name: "Base branch"
            onTextChanged: editor.set("base_branch", text)
        }
    }
    Labeled {
        label: "Branch pattern"
        visible: workspace.currentIndex === 0
        EntryField {
            id: pattern
            objectName: "templatePattern"
            Layout.fillWidth: true
            mono: true
            placeholderText: "fix/{ticket}-{title}"
            Accessible.name: "Branch pattern"
            onTextChanged: editor.set("branch_pattern", text)
        }
    }
    Labeled {
        label: "Remote control"
        Dropdown {
            id: remote
            Layout.fillWidth: true
            model: ["As in Settings", "On", "Off"]
            Accessible.name: "Remote control"
            onActivated: editor.set("remote_control", currentIndex === 0 ? "" : currentIndex === 1)
        }
    }
    Words { text: "First message"; font.weight: Font.DemiBold }
    EntryArea {
        id: message
        objectName: "templateMessage"
        Layout.fillWidth: true
        implicitHeight: Look.size(180)
        area.Accessible.name: "First message"
        placeholderText: "Write what the agent should do. {a word} in braces is a blank to fill in."
        onTextChanged: editor.set("first_prompt", text)
    }
    Flow {
        Layout.fillWidth: true
        spacing: Look.s
        visible: editor.preview.blanks !== undefined && editor.preview.blanks.length > 0
        Words { text: "Blanks"; quiet: true; small: true; height: Look.size(22); verticalAlignment: Text.AlignVCenter }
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
    Words { visible: message.text !== ""; text: "Preview with sample values"; quiet: true; small: true }
    Rectangle {
        visible: message.text !== ""
        Layout.fillWidth: true
        implicitHeight: shown.implicitHeight + Look.l * 2
        radius: Look.radius
        color: Look.hover
        Text {
            id: shown
            objectName: "templatePreview"
            x: Look.l
            y: Look.l
            width: parent.width - Look.l * 2
            textFormat: Text.RichText // made of escaped text by app.templates
            wrapMode: Text.Wrap
            color: Look.ink
            text: editor.preview.html || ""
        }
    }
}
