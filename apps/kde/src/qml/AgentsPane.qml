import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Repo defaults used when starting agents (repos.list / repos.save).
SettingsPane {
    id: pane
    title: "Agents"
    showSave: false
    property var editing: null

    QQC2.Label { text: "Repos Switchyard knows about, with the defaults used for new agents."; opacity: 0.75; wrapMode: Text.Wrap; Layout.fillWidth: true }
    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.repos !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load repos: " + app.loadErrors.repos)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    QQC2.Switch {
        id: stepLists
        objectName: "settingStepLists"
        visible: app.progress.supported
        property string error: ""
        text: "Let agents keep a list of their steps"
        checked: app.settings.step_lists !== false
        // Saved on the click; the switch then says what is stored.
        onToggled: app.call("settings.save", { settings: { step_lists: checked } }, function(ok, r, m) {
            stepLists.error = ok ? "" : m
            stepLists.checked = Qt.binding(() => app.settings.step_lists !== false)
        })
    }
    QQC2.Label { visible: stepLists.visible; Layout.fillWidth: true; wrapMode: Text.Wrap; opacity: 0.75; font: Kirigami.Theme.smallFont; text: "For agents that Switchyard starts or continues. Nothing is written into the tools' own settings." }
    Kirigami.InlineMessage { Layout.fillWidth: true; visible: stepLists.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(stepLists.error) }

    Repeater {
        model: app.repos
        delegate: Rectangle {
            required property var modelData
            Layout.fillWidth: true
            implicitHeight: rc.implicitHeight + Kirigami.Units.largeSpacing * 2
            radius: Kirigami.Units.cornerRadius
            color: Kirigami.Theme.alternateBackgroundColor
            RowLayout {
                id: rc
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; margins: Kirigami.Units.largeSpacing }
                ColumnLayout {
                    Layout.fillWidth: true
                    QQC2.Label { textFormat: Text.PlainText; text: modelData.path; font.family: "monospace"; font.bold: true; elide: Text.ElideMiddle; Layout.fillWidth: true }
                    QQC2.Label { textFormat: Text.PlainText; text: "Base " + modelData.default_base_branch + ", " + (modelData.default_agent === "codex" ? "Codex" : "Claude Code") + ", worktrees in " + modelData.worktree_root; opacity: 0.75; elide: Text.ElideRight; Layout.fillWidth: true }
                }
                QQC2.Button { text: "Edit..."; icon.name: "document-edit"; onClicked: { pane.editing = modelData; repoDialog.open() } }
            }
        }
    }
    QQC2.Label { visible: app.repos.length === 0 && app.loadErrors.repos === undefined; text: "No repos yet. Add one to give new agents sensible defaults."; opacity: 0.75 }
    QQC2.Button { text: "Add repo..."; icon.name: "list-add"; onClicked: { pane.editing = null; repoDialog.open() } }

    SyDialog {
        id: repoDialog
        title: pane.editing ? "Edit repo" : "Add repo"
        property string error: ""
        onOpened: {
            error = ""
            const r = pane.editing || { path: "", default_base_branch: "main", default_agent: app.settings.default_agent || "claude", worktree_root: "" }
            path.text = r.path; base.text = r.default_base_branch; agent.currentIndex = r.default_agent === "codex" ? 1 : 0
            root.text = r.worktree_root
        }
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.FormLayout {
                Layout.fillWidth: true
                QQC2.TextField { id: path; Kirigami.FormData.label: "Path:"; Layout.fillWidth: true; font.family: "monospace"; readOnly: pane.editing !== null }
                QQC2.TextField { id: base; Kirigami.FormData.label: "Default base branch:"; Layout.fillWidth: true; font.family: "monospace" }
                QQC2.ComboBox { id: agent; Kirigami.FormData.label: "Default agent:"; model: ["Claude Code", "Codex"] }
                QQC2.TextField { id: root; Kirigami.FormData.label: "Worktree root:"; Layout.fillWidth: true; font.family: "monospace" }
            }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: repoDialog.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(repoDialog.error) }
            DialogButtons {
                acceptText: "Save"
                acceptEnabled: path.text.trim() !== "" && base.text.trim() !== ""
                onRejected: repoDialog.close()
                onAccepted: app.call("repos.save", { repo: { path: path.text.trim(), default_base_branch: base.text.trim(), default_agent: agent.currentIndex === 1 ? "codex" : "claude", worktree_root: root.text.trim() } },
                    function(ok, r, m) { if (ok) repoDialog.close(); else repoDialog.error = m })
            }
        }
    }
}
