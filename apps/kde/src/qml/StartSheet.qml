import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Start N agents": a line per ticket, one template for all, each line with its own result (app.startPlan).
SyDialog {
    id: sheet
    objectName: "startSheet"
    readonly property var plan: app.startPlan
    title: plan.done ? "Started" : plan.startCount === 1 ? "Start 1 agent" : "Start " + plan.startCount + " agents"
    preferredWidth: Look.size(800)
    function start(items) { plan.begin(items); template.currentIndex = 0; folder.text = ""; folder.fromTemplate = ""; chips.files.clear(); open() }
    Connections {
        target: chips.files
        function onChanged() {
            sheet.plan.setAttachments(chips.files.paths)
            sheet.plan.setBundles(chips.files.bundlePaths)
        }
    }
    Connections { target: sheet.plan; function onChanged() { if (sheet.plan.done) chips.files.clear() } }
    onClosed: plan.end()
    /// Brings the first line that could not start into view: its reason must not wait below the fold.
    function showFailure() {
        const flick = sheet.flickable
        for (let i = 0; i < cards.count; ++i) {
            const card = cards.itemAt(i)
            if (!card || card.line.status !== "failed") continue
            const top = card.mapToItem(flick.contentItem, 0, 0).y
            const wanted = Math.min(top, Math.max(flick.contentY, top + card.height - flick.height))
            flick.contentY = Math.max(0, wanted)
            return
        }
    }

    Timer { id: reveal; interval: 100; onTriggered: sheet.showFailure() }

    ColumnLayout {
        id: body
        spacing: Kirigami.Units.largeSpacing
        RowLayout {
            visible: app.templates.supported && app.templates.list.length > 0
            spacing: Look.s
            Words { text: "Template" }
            Dropdown {
                id: template
                objectName: "startTemplate"
                Layout.preferredWidth: Look.size(320)
                Accessible.name: "Template"
                textRole: "name"
                valueRole: "key"
                model: [{ key: "", name: "None" }].concat(app.templates.list)
                onActivated: sheet.plan.useTemplate(currentValue)
            }
        }
        // One place for all the agents; a template sets it, and it can be changed after that.
        RowLayout {
            spacing: Look.s
            Words { text: "Work in" }
            Segments {
                objectName: "startWorkspaceChoice"
                prefix: "startWorkspace-"
                options: [{ id: "worktree", label: "Repo + new worktree" }, { id: "folder", label: "Existing folder" }, { id: "scratch", label: "Scratch folder" }]
                current: sheet.plan.workspace
                onPicked: (id) => sheet.plan.setWorkspace(id)
            }
        }
        RowLayout {
            // Also when a template names the folder: it is there to be seen and changed.
            visible: sheet.plan.workspace === "folder"
            spacing: Look.s
            Words { text: "Folder" }
            EntryField {
                id: folder
                objectName: "startFolder"
                Layout.fillWidth: true
                mono: true
                placeholderText: "/path/to/folder"
                Accessible.name: "Folder"
                onTextChanged: sheet.plan.setFolder(text)
                // What the template names is put in, and goes with it; what the owner typed stays.
                property string fromTemplate: ""
                Connections {
                    target: sheet.plan
                    function onChanged() {
                        const named = sheet.plan.templateFolder
                        if (named === folder.fromTemplate) return
                        if (folder.text === "" || folder.text === folder.fromTemplate) folder.text = named
                        folder.fromTemplate = named
                    }
                }
                Keys.onPressed: (event) => chips.paste(event)
            }
        }
        Repeater {
            // By name only, so that typing does not rebuild the fields.
            model: sheet.plan.blanks.join("\n").split("\n").filter(b => b !== "")
            RowLayout {
                id: blank
                required property string modelData
                spacing: Look.s
                Words { text: blank.modelData }
                EntryField {
                    objectName: "startBlank_" + blank.modelData
                    Layout.fillWidth: true
                    Accessible.name: blank.modelData
                    // A field made again shows what will be sent.
                    Component.onCompleted: text = sheet.plan.value(blank.modelData)
                    Keys.onPressed: (event) => chips.paste(event)
                    onTextChanged: sheet.plan.setValue(blank.modelData, text)
                }
            }
        }
        AttachmentChips {
            id: chips
            Layout.fillWidth: true
            visible: app.attachments.supported && !sheet.plan.done
            DropArea {
                parent: sheet.contentItem
                anchors.fill: parent
                enabled: chips.visible
                keys: ["text/uri-list"]
                onDropped: (drop) => { if (chips.files.addUrls(drop.urls)) drop.accept() }
            }
        }
        // Once for all the lines, under the fields they share.
        KindNotes {
            objectName: "startKindNote"
            Layout.fillWidth: true
            readonly property bool openCode: sheet.plan.lines.some(l => l.included && l.agent === "opencode")
            wire: openCode ? "opencode" : ""
        }
        Repeater {
            id: cards
            // By count, so that a line keeps its fields while it changes.
            model: sheet.plan.lines.length
            Rectangle {
                id: card
                required property int index
                readonly property var line: sheet.plan.lines[index] || ({})
                readonly property bool fixed: line.status === "starting" || line.status === "started"
                objectName: "startLine_" + line.id
                Layout.fillWidth: true
                implicitHeight: column.implicitHeight + Look.m * 2
                radius: Look.cardRadius
                color: Look.card
                border.color: Look.line

                function show(field, text) { if (field.text !== text) field.text = text }
                function fill() {
                    if (!line.id) return
                    if (repo.editText !== line.repo) repo.editText = line.repo
                    if (!branch.activeFocus) { show(branch, line.branch); branch.cursorPosition = 0 } // the start of a long name, not its end
                    if (line.agent) agent.select(line.agent)
                    host.currentIndex = Math.max(0, host.names.indexOf(line.host))
                }
                onLineChanged: fill()
                property bool refused: line.status === "failed"
                // Once the card has grown to hold the reason.
                onRefusedChanged: if (refused) reveal.restart()
                Component.onCompleted: fill()

                ColumnLayout {
                    id: column
                    x: Look.m
                    y: Look.m
                    width: parent.width - Look.m * 2
                    spacing: Kirigami.Units.smallSpacing
                    RowLayout {
                        Layout.fillWidth: true
                        Tick {
                            objectName: "startInclude_" + card.line.id
                            checked: card.line.included === true
                            enabled: !card.fixed
                            Accessible.name: "Start " + card.line.title
                            onToggled: sheet.plan.setIncluded(card.line.id, checked)
                        }
                        QQC2.Label { textFormat: Text.PlainText; text: card.line.ticket || ""; font.family: "monospace"; opacity: 0.7 }
                        QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; text: card.line.title || ""; font.bold: true; elide: Text.ElideRight }
                        QQC2.Label {
                            objectName: "startStatus_" + card.line.id
                            textFormat: Text.PlainText
                            text: card.line.status === "starting" ? "Starting\u2026" : card.line.status === "started" ? "Started"
                                : card.line.status === "failed" ? "Failed" : card.line.looking ? "Finding the repository\u2026" : ""
                            color: card.line.status === "started" ? Kirigami.Theme.positiveTextColor
                                 : card.line.status === "failed" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
                        }
                    }
                    QQC2.Label {
                        visible: (card.line.agentName || "") !== "" && !card.line.included
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                        opacity: 0.7
                        text: "\u201c" + card.line.agentName + "\u201d already works on this one."
                    }
                    RowLayout {
                        visible: card.line.included === true
                        enabled: !card.fixed
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing
                        EditableDropdown {
                            id: repo
                            objectName: "startRepo_" + card.line.id
                            visible: sheet.plan.needsRepo
                            Layout.fillWidth: true
                            Layout.preferredWidth: Look.size(240)
                            model: app.repos.map(r => r.path)
                            Accessible.name: "Repository"
                            onModelChanged: card.fill()
                            onActivated: sheet.plan.setRepo(card.line.id, currentText)
                            Connections { target: repo.contentItem; function onTextEdited() { sheet.plan.setRepo(card.line.id, repo.editText) } }
                        }
                        EntryField {
                            id: branch
                            objectName: "startBranch_" + card.line.id
                            visible: sheet.plan.needsRepo
                            Layout.fillWidth: true
                            Layout.preferredWidth: Look.size(200)
                            mono: true
                            Accessible.name: "Branch"
                            onTextEdited: sheet.plan.setBranch(card.line.id, text)
                        }
                        KindDropdown { id: agent; objectName: "startAgent_" + card.line.id; implicitWidth: Look.size(140); Accessible.name: "Agent"; onActivated: sheet.plan.setAgent(card.line.id, wire) }
                        Dropdown {
                            id: host
                            implicitWidth: Look.size(140)
                            readonly property var names: app.hostNames.concat(card.line.host && app.hostNames.indexOf(card.line.host) < 0 ? [card.line.host] : [])
                            model: names.map(h => app.hostNames.indexOf(h) < 0 ? h + " (not found)" : h)
                            visible: count > 1
                            onModelChanged: card.fill()
                            Accessible.name: "Computer"
                            onActivated: sheet.plan.setHost(card.line.id, names[currentIndex])
                        }
                    }
                    WorksAs {
                        visible: app.account.supported && card.line.included === true && card.line.status !== "started"
                        Layout.fillWidth: true
                        wanted: sheet.visible && visible
                        repoPath: card.line.folder || ""
                        host: card.line.host || "local"
                        prefix: "lineMark_" + card.line.id + "_"
                        askName: "lineAskAws_" + card.line.id
                    }
                    RowLayout {
                        visible: card.line.status === "failed"
                        Layout.fillWidth: true
                        QQC2.Label {
                            objectName: "startError_" + card.line.id
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            textFormat: Text.PlainText
                            text: card.line.error || ""
                            color: Kirigami.Theme.negativeTextColor
                        }
                        ActionButton { objectName: "startRetry_" + card.line.id; text: "Try again"; icon.name: "view-refresh"; onClicked: sheet.plan.retry(card.line.id) }
                    }
                }
            }
        }
    }

    footer: DialogButtons {
        objectName: "startButtons"
        acceptText: sheet.plan.done ? "Close" : sheet.title
        acceptEnabled: sheet.plan.done || sheet.plan.canStart
        cancelText: sheet.plan.done ? "" : "Cancel"
        onRejected: sheet.close()
        onAccepted: sheet.plan.done ? sheet.close() : sheet.plan.start()
    }
}
