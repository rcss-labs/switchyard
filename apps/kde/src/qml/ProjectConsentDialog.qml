import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The project has its own settings that run outside the policy (hooks, MCP servers, other risky settings such as a
/// status line command). The owner decides before the agent starts. There is deliberately no default button: allowing
/// must be a clear, deliberate click. When some files cannot be shown at all, trust is not offered (Core refuses it).
SyDialog {
    id: dialog
    property var agent: ({})
    readonly property var entries: agent && agent.outsidePolicy ? Array.prototype.slice.call(agent.outsidePolicy) : []
    readonly property var unreviewable: agent && agent.unreviewableFiles ? Array.prototype.slice.call(agent.unreviewableFiles) : []
    readonly property bool canTrust: unreviewable.length === 0
    property bool busy: false
    title: canTrust ? "This project has settings that run outside the policy" : "Some of this project's files cannot be reviewed"
    preferredWidth: Kirigami.Units.gridUnit * 42

    function decide(options) {
        busy = true; error.text = ""
        app.call("sessions.retry", Object.assign({ id: agent.id }, options), function(ok, r, m) {
            busy = false
            if (ok) dialog.close(); else error.text = m
        })
    }
    onOpened: { busy = false; error.text = ""; entriesView.forceActiveFocus() }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "consentIntro"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: dialog.canTrust
                ? "These hooks, MCP servers and settings come from the project. They run on this computer with your access, outside the agent's policy and sandbox. Nothing has started yet."
                : "Switchyard cannot show these files, so it cannot tell you what they would run, and it will not trust them. Nothing has started yet."
        }
        // Files that cannot be shown, each with its reason.
        ColumnLayout {
            objectName: "consentUnreviewable"
            visible: dialog.unreviewable.length > 0
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: dialog.unreviewable
                QQC2.Label {
                    required property string modelData
                    Layout.fillWidth: true
                    text: modelData
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAnywhere
                    font.family: "monospace"
                    color: Kirigami.Theme.negativeTextColor
                }
            }
        }
        QQC2.ScrollView {
            visible: dialog.entries.length > 0
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(entriesColumn.implicitHeight + Kirigami.Units.largeSpacing * 2, Kirigami.Units.gridUnit * 14)
            background: Rectangle { color: Kirigami.Theme.alternateBackgroundColor; radius: Kirigami.Units.smallSpacing }
            Flickable {
                id: entriesView
                objectName: "consentHooksView"
                contentWidth: width
                contentHeight: entriesColumn.implicitHeight + Kirigami.Units.largeSpacing * 2
                clip: true
                focus: true
                ColumnLayout {
                    id: entriesColumn
                    objectName: "consentHooks"
                    x: Kirigami.Units.largeSpacing
                    y: Kirigami.Units.largeSpacing
                    width: entriesView.width - Kirigami.Units.largeSpacing * 2 - Kirigami.Units.gridUnit
                    spacing: Kirigami.Units.smallSpacing
                    Repeater {
                        model: dialog.entries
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
            text: "Running without the project's settings loads none of its project or local settings. That also ignores its CLAUDE.md, its skills and its .mcp.json, not only what is listed above."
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
                text: dialog.canTrust ? "Start without the repository's Claude settings" : "Run without the project's settings"
                enabled: !dialog.busy
                onClicked: dialog.decide({ isolate_project: true })
            }
            // Core refuses trust when files cannot be reviewed, so the button is not there at all.
            QQC2.Button {
                objectName: "consentAllow"
                visible: dialog.canTrust
                text: "Allow and start"
                enabled: !dialog.busy
                onClicked: dialog.decide({ trust_project_hooks: true })
            }
        }
    }
}
