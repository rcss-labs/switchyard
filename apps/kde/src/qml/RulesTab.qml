import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Effective CLAUDE.md / AGENTS.md, global to folder, for this agent's CLI with the other tool's files alongside.
Item {
    id: tab
    property var agent: ({})
    property bool active: true
    readonly property string own: agent.agent === "codex" ? "codex" : "claude"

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

    component RulesView: RowLayout {
        property var result
        spacing: 0
        function filesFor(agentKind) {
            const order = { global: 0, repo: 1, folder: 2 }
            return (result || []).filter(f => f.agent === agentKind).sort((a, b) => order[a.scope] - order[b.scope])
        }
        RulesColumn {
            // Two equal halves, however narrow the panel is.
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredWidth: 1; Layout.minimumWidth: 0
            title: (tab.own === "codex" ? "AGENTS.md" : "CLAUDE.md") + " (read by this agent)"
            files: filesFor(tab.own)
        }
        Kirigami.Separator { Layout.fillHeight: true }
        RulesColumn {
            // Two equal halves, however narrow the panel is.
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredWidth: 1; Layout.minimumWidth: 0
            title: (tab.own === "codex" ? "CLAUDE.md" : "AGENTS.md") + " (other tool, for comparison)"
            files: filesFor(tab.own === "codex" ? "claude" : "codex")
            dim: true
        }
    }

    component RulesColumn: ColumnLayout {
        property string title
        property var files: []
        property bool dim: false
        spacing: 0
        QQC2.Label { textFormat: Text.PlainText; text: title; font.bold: true; wrapMode: Text.Wrap; Layout.fillWidth: true; Layout.margins: Kirigami.Units.smallSpacing; opacity: dim ? 0.7 : 1 }
        Kirigami.Separator { Layout.fillWidth: true }
        ListView {
            id: lv
            Layout.fillWidth: true; Layout.fillHeight: true
            clip: true
            model: files
            spacing: Kirigami.Units.smallSpacing
            topMargin: Kirigami.Units.smallSpacing
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            delegate: Rectangle {
                required property var modelData
                width: ListView.view.width - Kirigami.Units.largeSpacing * 2
                x: Kirigami.Units.largeSpacing
                implicitHeight: c.implicitHeight + Kirigami.Units.largeSpacing * 2
                height: implicitHeight
                radius: Kirigami.Units.cornerRadius
                color: Kirigami.Theme.alternateBackgroundColor
                ColumnLayout {
                    id: c
                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
                    RowLayout {
                        Chip { text: modelData.scope }
                        QQC2.Label { textFormat: Text.PlainText; text: modelData.path; font.family: "monospace"; elide: Text.ElideMiddle; Layout.fillWidth: true; Layout.minimumWidth: 0 }
                        QQC2.ToolButton {
                            icon.name: "document-edit"
                            text: "Open"
                            display: c.width < Kirigami.Units.gridUnit * 18 ? QQC2.AbstractButton.IconOnly : QQC2.AbstractButton.TextBesideIcon
                            onClicked: Qt.openUrlExternally("file://" + modelData.path)
                            QQC2.ToolTip.text: "Open in your default editor"
                            QQC2.ToolTip.visible: hovered
                        }
                    }
                    QQC2.Label { textFormat: Text.PlainText; text: modelData.content; font.family: "monospace"; wrapMode: Text.Wrap; Layout.fillWidth: true; opacity: dim ? 0.7 : 1 }
                }
            }
            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: lv.count === 0
                text: "No file"
            }
        }
    }
}
