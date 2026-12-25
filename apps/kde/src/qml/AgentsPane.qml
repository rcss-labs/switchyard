import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Repo defaults used when starting agents (repos.list / repos.save). Settings calls it "Repositories".
SettingsPane {
    id: pane
    title: "Repositories"
    heading: "Repositories"
    sub: "Repos Switchyard knows about, with the defaults used for new agents."
    property var editing: null
    actions: ActionButton { objectName: "repoAdd"; kind: "primary"; icon.name: "list-add"; text: "Add repository"; onClicked: { pane.editing = null; repoDialog.open() } }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.repos !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load repos: " + app.loadErrors.repos)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    Card {
        visible: app.progress.supported
        SwitchRow {
            id: stepLists
            switchName: "settingStepLists"
            property string error: ""
            label: "Let agents keep a list of their steps"
            hint: "For agents that Switchyard starts or continues. Nothing is written into the tools' own settings."
            checked: app.settings.step_lists !== false
            // Saved on the click; the switch then says what is stored.
            onToggled: app.call("settings.save", { settings: { step_lists: checked } }, function(ok, r, m) {
                stepLists.error = ok ? "" : m
                stepLists.checked = Qt.binding(() => app.settings.step_lists !== false)
            })
        }
    }
    Kirigami.InlineMessage { Layout.fillWidth: true; visible: stepLists.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(stepLists.error) }

    Card {
        visible: app.repos.length > 0
        Repeater {
            model: app.repos
            delegate: ColumnLayout {
                id: repo
                required property var modelData
                required property int index
                Layout.fillWidth: true
                spacing: 0
                Rectangle { visible: repo.index > 0; Layout.fillWidth: true; Layout.leftMargin: Look.l; Layout.rightMargin: Look.l; implicitHeight: 1; color: Look.line }
                SettingRow {
                    label: repo.modelData.path
                    hint: "Base " + repo.modelData.default_base_branch + ", " + (repo.modelData.default_agent === "codex" ? "Codex" : "Claude Code") + ", worktrees in " + repo.modelData.worktree_root
                    iconName: "folder"
                    ActionButton { objectName: "repoEdit_" + repo.index; text: "Edit"; Accessible.name: "Edit " + repo.modelData.path; onClicked: { pane.editing = repo.modelData; repoDialog.open() } }
                }
            }
        }
    }
    EmptyNote {
        visible: app.repos.length === 0 && app.loadErrors.repos === undefined
        Layout.fillWidth: true
        title: "No repos yet"
        text: "Add one to give new agents sensible defaults."
    }

    SyDialog {
        id: repoDialog
        objectName: "repoDialog"
        title: pane.editing ? "Edit repo" : "Add repo"
        preferredWidth: Look.size(520)
        property string error: ""
        property string openedAs: ""
        property bool busy: false
        readonly property string typed: [path.text, base.text, agent.currentIndex, root.text].join("\n")
        readonly property bool dirty: opened && typed !== openedAs
        onDirtyChanged: app.setUnsavedSettings("The repository you are editing", dirty)
        onOpened: {
            error = ""
            busy = false
            const r = pane.editing || { path: "", default_base_branch: "main", default_agent: app.settings.default_agent || "claude", worktree_root: "" }
            path.text = r.path; base.text = r.default_base_branch; agent.currentIndex = r.default_agent === "codex" ? 1 : 0
            root.text = r.worktree_root
            openedAs = typed
        }
        ColumnLayout {
            spacing: Look.l
            Labeled {
                label: "Path"
                EntryField { id: path; objectName: "repoPath"; Layout.fillWidth: true; mono: true; readOnly: pane.editing !== null; Accessible.name: "Path" }
                FolderButton { objectName: "repoPathChoose"; visible: pane.editing === null; what: "repository"; onChosen: (p) => path.text = p }
            }
            Labeled {
                label: "Default base branch"
                EntryField { id: base; objectName: "repoBase"; Layout.fillWidth: true; mono: true; Accessible.name: "Default base branch" }
            }
            Labeled {
                label: "Default agent"
                Dropdown { id: agent; objectName: "repoAgent"; model: ["Claude Code", "Codex"]; Accessible.name: "Default agent" }
            }
            Labeled {
                label: "Worktree root"
                EntryField { id: root; objectName: "repoRoot"; Layout.fillWidth: true; mono: true; Accessible.name: "Worktree root" }
                FolderButton { objectName: "repoRootChoose"; what: "worktree root"; onChosen: (p) => root.text = p }
            }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: repoDialog.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(repoDialog.error) }
            DialogButtons {
                objectName: "repoButtons"
                acceptText: "Save"
                busy: repoDialog.busy
                acceptEnabled: path.text.trim() !== "" && base.text.trim() !== ""
                onRejected: repoDialog.close()
                onAccepted: {
                    repoDialog.busy = true
                    app.call("repos.save", { repo: { path: path.text.trim(), default_base_branch: base.text.trim(), default_agent: agent.currentIndex === 1 ? "codex" : "claude", worktree_root: root.text.trim() } },
                        function(ok, r, m) { repoDialog.busy = false; if (ok) repoDialog.close(); else repoDialog.error = m })
                }
            }
        }
    }
}
