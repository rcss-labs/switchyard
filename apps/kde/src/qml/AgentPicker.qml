import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Which agent: for something that is put into its message field. Names are plain text.
SyDialog {
    id: picker
    objectName: "agentPicker"
    title: "Into which agent's message field?"
    property var done: null
    property var entries: []
    function ask(then) { done = then; entries = app.liveAgents(); open() }
    preferredWidth: Kirigami.Units.gridUnit * 22
    preferredHeight: choices.implicitHeight + topPadding + bottomPadding + (header ? header.height : 0)
    ColumnLayout {
        id: choices
        spacing: 0
        QQC2.Label { visible: picker.entries.length === 0; text: "No agent is running." }
        Repeater {
            model: picker.entries
            QQC2.ItemDelegate {
                id: entry
                required property var modelData
                objectName: "agentChoice"
                Layout.fillWidth: true
                onClicked: { const then = picker.done; const id = entry.modelData.id; picker.close(); then(id) }
                contentItem: QQC2.Label { textFormat: Text.PlainText; elide: Text.ElideRight; text: entry.modelData.name }
            }
        }
    }
}
