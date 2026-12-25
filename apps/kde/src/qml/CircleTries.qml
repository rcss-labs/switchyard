import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Show the tries": time, command, the line of the error, and whether files changed before each.
SyDialog {
    id: dialog
    objectName: "circleTries"
    title: "The tries"
    preferredWidth: Kirigami.Units.gridUnit * 36
    preferredHeight: Kirigami.Units.gridUnit * 26 // the list arrives after it opened
    function show(id) { app.circles.watchTries(id); open() }
    onClosed: app.circles.unwatchTries()

    ColumnLayout {
        spacing: Look.l
        Words { visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; text: app.circles.triesProblem; color: Look.toneInk("bad") }
        Repeater {
            model: app.circles.tries.length
            ColumnLayout {
                id: one
                required property int index
                readonly property var value: app.circles.tries[index] || ({})
                Layout.fillWidth: true
                spacing: Look.xs
                Words { text: (one.value.at || "") + (one.value.changed ? "   " + one.value.changed : ""); quiet: true; small: true }
                Words { objectName: "tryCommand_" + one.index; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; textFormat: Text.PlainText; font.family: "monospace"; text: "$ " + (one.value.command || "") }
                Words { Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; font.family: "monospace"; color: Look.toneInk("bad"); text: one.value.error || "" }
            }
        }
    }
}
