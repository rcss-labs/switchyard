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
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: app.circles.triesProblem }
        Repeater {
            model: app.circles.tries.length
            ColumnLayout {
                id: one
                required property int index
                readonly property var value: app.circles.tries[index] || ({})
                Layout.fillWidth: true
                spacing: 1
                QQC2.Label { textFormat: Text.PlainText; text: (one.value.at || "") + (one.value.changed ? "   " + one.value.changed : ""); opacity: 0.7; font: Kirigami.Theme.smallFont }
                QQC2.Label { objectName: "tryCommand_" + one.index; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; textFormat: Text.PlainText; font.family: "monospace"; text: "$ " + (one.value.command || "") }
                QQC2.Label { Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; textFormat: Text.PlainText; font.family: "monospace"; color: Kirigami.Theme.negativeTextColor; text: one.value.error || "" }
            }
        }
    }
}
