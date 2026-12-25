import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// Which agent: for something that is put into its message field. Names are plain text.
SyDialog {
    id: picker
    objectName: "agentPicker"
    title: "Into which agent's message field?"
    property var done: null
    property var entries: []
    function ask(then) { done = then; entries = app.liveAgents(); open() }
    preferredWidth: Look.size(460)
    ColumnLayout {
        spacing: Look.xs
        Words { visible: picker.entries.length === 0; text: "No agent is running." }
        Repeater {
            model: picker.entries
            ActionButton {
                required property var modelData
                objectName: "agentChoice"
                Layout.fillWidth: true
                kind: "normal"
                text: modelData.name
                onClicked: { const then = picker.done; const id = modelData.id; picker.close(); then(id) }
            }
        }
    }
}
