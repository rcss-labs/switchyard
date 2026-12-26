import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// Effective CLAUDE.md / AGENTS.md, global to folder, for this agent's CLI with the other tool's files alongside, or
/// under them where the panel is narrow.
Item {
    id: tab
    property var agent: ({})
    property bool active: true
    readonly property var agentKind: (app.agentKinds || []).find(k => k.wire === agent.agent) || null
    /// The rules file this agent reads; the other tool's is shown for comparison.
    readonly property string own: agentKind && agentKind.rules_file ? agentKind.rules_file : agent.agent === "codex" ? "AGENTS.md" : "CLAUDE.md"
    readonly property string other: own === "AGENTS.md" ? "CLAUDE.md" : "AGENTS.md"

    RemoteText {
        active: tab.active
        anchors.fill: parent
        method: "sessions.rules"
        agentId: tab.agent.id || ""
        emptyTitle: "No rule files found"
        emptyText: "Neither CLAUDE.md nor AGENTS.md exists at the global, repo or folder level for this agent."
        isEmpty: function(r) { return !r || r.length === 0 }
        delegate: RulesView {}
    }

    component RulesView: Flickable {
        id: view
        property var result
        contentWidth: width
        contentHeight: grid.implicitHeight + Look.l * 2
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        acceptedButtons: Qt.NoButton // a drag selects
        QQC2.ScrollBar.vertical: ThinBar {}
        function fileName(path) { return (path || "").split("/").pop() }
        // A file is this agent's when its tool made it or it is the rules file of this agent's tool.
        function readByThisAgent(f) { return f.agent === tab.agent.agent || fileName(f.path) === tab.own }
        function sorted(files) {
            const order = { global: 0, repo: 1, folder: 2 }
            return files.slice().sort((a, b) => order[a.scope] - order[b.scope])
        }
        readonly property var ownFiles: sorted((result || []).filter(f => readByThisAgent(f)))
        readonly property var otherFiles: sorted((result || []).filter(f => !readByThisAgent(f)))
        GridLayout {
            id: grid
            x: Look.l
            y: Look.l
            width: view.width - Look.l * 2
            columns: width >= Look.size(600) ? 2 : 1
            columnSpacing: Look.l
            rowSpacing: Look.xl
            RulesColumn {
                title: tab.own + " (read by this agent)"
                files: view.ownFiles
            }
            RulesColumn {
                title: tab.other + " (other tool, for comparison)"
                files: view.otherFiles
                dim: true
            }
        }
    }

    component RulesColumn: ColumnLayout {
        id: column
        property string title
        property var files: []
        property bool dim: false
        // Two equal halves side by side, however narrow.
        Layout.fillWidth: true
        Layout.preferredWidth: 1
        Layout.minimumWidth: 0
        Layout.alignment: Qt.AlignTop
        spacing: Look.s
        Words { text: column.title; font.weight: Font.DemiBold; wrapMode: Text.Wrap; Layout.fillWidth: true; quiet: column.dim }
        Words { visible: column.files.length === 0; text: "No file"; quiet: true }
        Repeater {
            model: column.files
            delegate: Rectangle {
                id: card
                required property var modelData
                Layout.fillWidth: true
                implicitHeight: c.implicitHeight + Look.m * 2
                radius: Look.cardRadius
                color: Look.card
                border.color: Look.line
                ColumnLayout {
                    id: c
                    x: Look.m
                    y: Look.m
                    width: parent.width - Look.m * 2
                    spacing: Look.s
                    RowLayout {
                        spacing: Look.s
                        Pill { text: card.modelData.scope }
                        Words { text: card.modelData.path; font.family: "monospace"; elide: Text.ElideMiddle; Layout.fillWidth: true; Layout.minimumWidth: 0; small: true }
                        ActionButton {
                            kind: "ghost"
                            icon.name: "document-edit"
                            text: c.width < Look.size(320) ? "" : "Open"
                            tip: "Open in your default editor"
                            Accessible.name: "Open " + card.modelData.path
                            onClicked: Qt.openUrlExternally("file://" + card.modelData.path)
                        }
                    }
                    TextEdit {
                        Layout.fillWidth: true
                        readOnly: true
                        selectByMouse: true
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        text: card.modelData.content
                        color: column.dim ? Look.quiet : Look.ink
                        selectionColor: Brand.signalOrange
                        selectedTextColor: Brand.carbon
                        font.family: "monospace"
                        font.pixelSize: Look.size(13)
                    }
                }
            }
        }
    }
}
