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
    preferredWidth: Kirigami.Units.gridUnit * 46
    function start(items) { plan.begin(items); template.currentIndex = 0; folder.text = ""; chips.files.clear(); open() }
    Connections {
        target: chips.files
        function onChanged() {
            sheet.plan.setAttachments(chips.files.paths)
            sheet.plan.setBundles(chips.files.bundlePaths)
        }
    }
    Connections { target: sheet.plan; function onChanged() { if (sheet.plan.done) chips.files.clear() } }
    onClosed: plan.end()
    // Kirigami.Dialog binds the scrolled height to itself, so content that is filled after start stays at no height.
    preferredHeight: body.implicitHeight + (header ? header.height : 0) + (footer ? footer.height : 0) + topPadding + bottomPadding
    Binding {
        target: sheet.contentItem.contentItem
        property: "contentHeight"
        value: body.implicitHeight + sheet.contentItem.topPadding + sheet.contentItem.bottomPadding
    }

    /// Brings the first line that could not start into view: its reason must not wait below the fold.
    function showFailure() {
        const flick = sheet.contentItem.contentItem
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
            QQC2.Label { text: "Template:" }
            QQC2.ComboBox {
                id: template
                objectName: "startTemplate"
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                textRole: "name"
                valueRole: "key"
                model: [{ key: "", name: "None" }].concat(app.templates.list)
                onActivated: sheet.plan.useTemplate(currentValue)
            }
        }
        RowLayout {
            visible: sheet.plan.needsFolder
            QQC2.Label { text: "Folder:" }
            QQC2.TextField {
                id: folder
                objectName: "startFolder"
                Layout.fillWidth: true
                font.family: "monospace"
                placeholderText: "/path/to/folder"
                Accessible.name: "Folder"
                onTextChanged: sheet.plan.setFolder(text)
                Keys.onPressed: (event) => chips.paste(event)
            }
        }
        Repeater {
            // By name only, so that typing does not rebuild the fields.
            model: sheet.plan.blanks.join("\n").split("\n").filter(b => b !== "")
            RowLayout {
                id: blank
                required property string modelData
                QQC2.Label { textFormat: Text.PlainText; text: blank.modelData + ":" }
                QQC2.TextField {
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
                implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
                radius: Kirigami.Units.cornerRadius
                color: Qt.alpha(Kirigami.Theme.textColor, 0.045)

                function show(field, text) { if (field.text !== text) field.text = text }
                function fill() {
                    if (!line.id) return
                    if (repo.editText !== line.repo) repo.editText = line.repo
                    if (!branch.activeFocus) { show(branch, line.branch); branch.cursorPosition = 0 } // the start of a long name, not its end
                    agent.currentIndex = line.agent === "codex" ? 1 : 0
                    host.currentIndex = Math.max(0, host.names.indexOf(line.host))
                }
                onLineChanged: fill()
                property bool refused: line.status === "failed"
                // Once the card has grown to hold the reason.
                onRefusedChanged: if (refused) reveal.restart()
                Component.onCompleted: fill()

                ColumnLayout {
                    id: column
                    x: Kirigami.Units.largeSpacing
                    y: Kirigami.Units.largeSpacing
                    width: parent.width - Kirigami.Units.largeSpacing * 2
                    spacing: Kirigami.Units.smallSpacing
                    RowLayout {
                        Layout.fillWidth: true
                        QQC2.CheckBox {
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
                        QQC2.ComboBox {
                            id: repo
                            objectName: "startRepo_" + card.line.id
                            visible: sheet.plan.needsRepo
                            Layout.fillWidth: true
                            Layout.preferredWidth: Kirigami.Units.gridUnit * 14
                            editable: true
                            model: app.repos.map(r => r.path)
                            Accessible.name: "Repository"
                            onModelChanged: card.fill()
                            onActivated: sheet.plan.setRepo(card.line.id, currentText)
                            Connections { target: repo.contentItem; function onTextEdited() { sheet.plan.setRepo(card.line.id, repo.editText) } }
                        }
                        QQC2.TextField {
                            id: branch
                            objectName: "startBranch_" + card.line.id
                            visible: sheet.plan.needsRepo
                            Layout.fillWidth: true
                            Layout.preferredWidth: Kirigami.Units.gridUnit * 12
                            font.family: "monospace"
                            Accessible.name: "Branch"
                            onTextEdited: sheet.plan.setBranch(card.line.id, text)
                        }
                        QQC2.ComboBox { id: agent; model: ["Claude Code", "Codex"]; Accessible.name: "Agent"; onActivated: sheet.plan.setAgent(card.line.id, currentIndex === 1 ? "codex" : "claude") }
                        QQC2.ComboBox {
                            id: host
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
                        QQC2.Button { objectName: "startRetry_" + card.line.id; text: "Try again"; icon.name: "view-refresh"; onClicked: sheet.plan.retry(card.line.id) }
                    }
                }
            }
        }
    }

    footer: DialogButtons {
        objectName: "startButtons"
        acceptText: sheet.plan.done ? "Close" : sheet.title
        acceptEnabled: sheet.plan.done || sheet.plan.canStart
        onRejected: sheet.close()
        onAccepted: sheet.plan.done ? sheet.close() : sheet.plan.start()
    }
}
