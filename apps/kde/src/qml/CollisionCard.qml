import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Two agents, one file" (app.collisions). Only Send reaches an agent; "It is fine" only hides the card.
Rectangle {
    id: box
    required property var card
    readonly property string key: card.key || ""
    property bool telling: false
    onKeyChanged: telling = false
    readonly property bool writing: telling || (app.tell.revision >= 0 && (app.tell.hasDraft(key) || app.tell.wasSent(key)))

    implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
    color: card.muted ? "transparent" : Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(0.95, 0.45, 0.05, 0.12))
    border.color: Kirigami.Theme.disabledTextColor
    border.width: card.muted ? 1 : 0
    radius: card.muted ? 4 : 0

    ColumnLayout {
        id: column
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
        spacing: Kirigami.Units.smallSpacing
        QQC2.Label { objectName: "collisionHeadline"; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; textFormat: Text.PlainText; font.bold: true; text: box.card.headline || "" }
        Repeater {
            model: (box.card.sides || []).length
            RowLayout {
                id: side
                required property int index
                readonly property var value: (box.card.sides || [])[index] || ({})
                Layout.fillWidth: true
                QQC2.Label { Layout.fillWidth: true; elide: Text.ElideRight; textFormat: Text.PlainText; text: side.value.name || "" }
                QQC2.Label { objectName: "collisionLines_" + side.index; textFormat: Text.PlainText; text: side.value.line || ""; Layout.maximumWidth: box.width * 0.35; elide: Text.ElideRight }
                QQC2.Label { textFormat: Text.PlainText; text: side.value.state || ""; opacity: 0.7 }
            }
        }
        QQC2.Label { objectName: "collisionVerdict"; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: box.card.verdict || ""; opacity: box.card.muted ? 0.7 : 1 }
        QQC2.Label { objectName: "collisionSecondEnded"; visible: box.card.action === "ended"; textFormat: Text.PlainText; text: "The second agent has ended."; opacity: 0.7 }
        Flow {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing * 2
            QQC2.Button { objectName: "collisionShowBoth"; text: "Show both changes"; onClicked: app.collisions.openDiff(box.card.id) }
            QQC2.Button {
                objectName: "collisionTell"
                visible: box.card.action === "tell" && !box.writing && !box.card.quiet
                text: "Tell the second one"
                onClicked: {
                    box.telling = true
                    Qt.callLater(field.take)
                }
            }
            QQC2.Button {
                objectName: "collisionContinue"
                visible: box.card.action === "continue" && !box.card.quiet
                text: "Continue " + (box.card.secondName || "").replace(/&/g, "&&")
                onClicked: app.continueAgent(box.card.second)
            }
            QQC2.Button {
                objectName: "collisionFine"
                text: box.card.quiet ? "Undo" : "It is fine"
                onClicked: app.collisions.quiet(box.card.id, box.card.quiet ? "undo" : "pair")
            }
            QQC2.ToolButton {
                objectName: "collisionMore"
                icon.name: "overflow-menu"
                text: "More"
                display: QQC2.AbstractButton.IconOnly
                visible: !box.card.quiet
                onClicked: {
                    menu.id = box.card.id // the card it was opened for
                    menu.popup()
                }
                QQC2.Menu {
                    id: menu
                    property string id: ""
                    QQC2.MenuItem { objectName: "collisionNever"; text: "Never for this file in this project"; onTriggered: app.collisions.quiet(menu.id, "file") }
                }
            }
        }
        TellField {
            id: field
            visible: box.writing && box.card.action === "tell"
            Layout.fillWidth: true
            key: box.key
            prefill: box.card.words || ""
            fieldName: "collisionText"
            receiver: box.card.second || ""
            receiverName: box.card.secondName || ""
        }
    }
}
