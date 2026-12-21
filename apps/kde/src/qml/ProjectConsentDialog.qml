import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The repository has its own Claude hooks or MCP servers. They run outside the policy, so the owner decides before the
/// agent starts. There is deliberately no default button: allowing must be a clear, deliberate click.
SyDialog {
    id: dialog
    property var agent: ({})
    readonly property var hooks: agent && agent.outsidePolicy ? Array.prototype.slice.call(agent.outsidePolicy) : []
    property bool busy: false
    title: "This repository runs its own hooks"
    preferredWidth: Kirigami.Units.gridUnit * 42

    function decide(options) {
        busy = true; error.text = ""
        app.call("sessions.retry", Object.assign({ id: agent.id }, options), function(ok, r, m) {
            busy = false
            if (ok) dialog.close(); else error.text = m
        })
    }
    onOpened: { busy = false; error.text = ""; hooksView.forceActiveFocus() }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "These hooks and MCP servers come from the repository. They run on this computer with your access, outside the agent's policy and sandbox. Nothing has started yet."
        }
        QQC2.ScrollView {
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(hooksColumn.implicitHeight + Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 12)
            background: Rectangle { color: Kirigami.Theme.alternateBackgroundColor; radius: Kirigami.Units.smallSpacing }
            Flickable {
                id: hooksView
                contentWidth: width
                contentHeight: hooksColumn.implicitHeight + Kirigami.Units.largeSpacing * 2
                clip: true
                focus: true
                ColumnLayout {
                    id: hooksColumn
                    objectName: "consentHooks"
                    x: Kirigami.Units.largeSpacing
                    y: Kirigami.Units.largeSpacing
                    width: hooksView.width - Kirigami.Units.largeSpacing * 2
                    spacing: Kirigami.Units.smallSpacing
                    Repeater {
                        model: dialog.hooks
                        QQC2.Label {
                            required property string modelData
                            Layout.fillWidth: true
                            text: modelData
                            textFormat: Text.PlainText
                            wrapMode: Text.WrapAnywhere
                            font.family: "monospace"
                        }
                    }
                }
            }
        }
        Kirigami.InlineMessage { id: error; Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Error }

        QQC2.Label {
            objectName: "consentIsolateNote"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            font: Kirigami.Theme.smallFont
            opacity: 0.8
            text: "Starting without the repository's Claude settings loads none of its project settings. That also ignores its CLAUDE.md and its skills, not only the hooks."
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            QQC2.Button { objectName: "consentDiscard"; text: "Discard"; enabled: !dialog.busy; onClicked: {
                dialog.busy = true; error.text = ""
                app.call("sessions.discard", { id: dialog.agent.id }, function(ok, r, m) { dialog.busy = false; if (ok) dialog.close(); else error.text = m })
            } }
            Item { Layout.fillWidth: true }
            QQC2.Button {
                objectName: "consentIsolate"
                text: "Start without the repository's Claude settings"
                enabled: !dialog.busy
                onClicked: dialog.decide({ isolate_project: true })
            }
            QQC2.Button {
                objectName: "consentAllow"
                text: "Allow and start"
                enabled: !dialog.busy
                onClicked: dialog.decide({ trust_project_hooks: true })
            }
        }
    }
}
