import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// All files that two agents change.
SyDialog {
    id: dialog
    objectName: "collisionsPanel"
    title: "Two agents, one file"
    preferredWidth: Kirigami.Units.gridUnit * 36
    preferredHeight: Kirigami.Units.gridUnit * 30
    readonly property bool wanted: app.collisions.panelOpen
    onWantedChanged: wanted ? open() : close()
    onClosed: app.collisions.panelOpen = false
    readonly property var cards: app.collisions.revision >= 0 ? app.collisions.cards : []

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { visible: dialog.cards.length === 0; text: "No two agents change the same file."; textFormat: Text.PlainText }
        Repeater {
            model: dialog.cards.length
            CollisionCard {
                required property int index
                Layout.fillWidth: true
                card: dialog.cards[index] || ({})
            }
        }
        Repeater {
            model: app.collisions.notes.length
            QQC2.Label { required property int index; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; opacity: 0.7; text: app.collisions.notes[index] || "" }
        }
        QQC2.Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.7
            font: Kirigami.Theme.smallFont
            text: "Lines that do not touch can still break each other. Agents on different computers are not compared."
        }
    }
}
