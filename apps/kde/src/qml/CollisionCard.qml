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

    implicitHeight: column.implicitHeight + Look.m * 2
    color: card.muted ? "transparent" : Qt.tint(Look.page, Look.toneWash("attention"))
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }

    ColumnLayout {
        id: column
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Look.m; leftMargin: Look.xl; rightMargin: Look.xl }
        spacing: Look.s
        Words { objectName: "collisionHeadline"; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; font.weight: Font.DemiBold; text: box.card.headline || "" }
        Repeater {
            model: (box.card.sides || []).length
            RowLayout {
                id: side
                required property int index
                readonly property var value: (box.card.sides || [])[index] || ({})
                Layout.fillWidth: true
                Words { Layout.fillWidth: true; text: side.value.name || "" }
                Words { objectName: "collisionLines_" + side.index; text: side.value.line || ""; Layout.maximumWidth: box.width * 0.35 }
                Words { text: side.value.state || ""; quiet: true }
            }
        }
        Words { objectName: "collisionVerdict"; Layout.fillWidth: true; wrapMode: Text.Wrap; text: box.card.verdict || ""; quiet: box.card.muted === true }
        Words { objectName: "collisionSecondEnded"; visible: box.card.action === "ended"; text: "The second agent has ended."; quiet: true }
        Flow {
            Layout.fillWidth: true
            spacing: Look.s
            ActionButton { objectName: "collisionShowBoth"; text: "Show both changes"; onClicked: app.collisions.openDiff(box.card.id) }
            ActionButton {
                objectName: "collisionTell"
                visible: box.card.action === "tell" && !box.writing && !box.card.quiet
                text: "Tell the second one"
                onClicked: {
                    box.telling = true
                    Qt.callLater(field.take)
                }
            }
            ActionButton {
                objectName: "collisionContinue"
                visible: box.card.action === "continue" && !box.card.quiet
                text: "Continue " + (box.card.secondName || "").replace(/&/g, "&&")
                onClicked: app.continueAgent(box.card.second)
            }
            ActionButton {
                objectName: "collisionFine"
                text: box.card.quiet ? "Undo" : "It is fine"
                onClicked: app.collisions.quiet(box.card.id, box.card.quiet ? "undo" : "pair")
            }
            ActionButton {
                objectName: "collisionMore"
                kind: "ghost"
                icon.name: "overflow-menu"
                tip: "More"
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
