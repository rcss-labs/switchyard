import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// The text the owner writes on an item, and what can be done with it. The text belongs to the item and stays until it
/// has arrived (app.itemActions).
Rectangle {
    id: box
    required property var item
    /// The item's actions that take a text.
    required property var actions
    readonly property string itemId: item.id || ""
    readonly property string busy: app.itemActions.revision >= 0 ? app.itemActions.busy(itemId) : ""
    readonly property bool drafting: app.itemActions.revision >= 0 && app.itemActions.drafting(itemId)
    readonly property string blocked: actions.map(a => a.blocked).filter(t => t !== "")[0] || ""
    readonly property string writer: app.settings.default_agent === "codex" ? "Codex" : "Claude"
    /// The item the field's text is of.
    property string boundId: ""
    property bool filling: false

    function fill() {
        filling = true
        boundId = itemId
        const text = app.itemActions.draft(itemId)
        if (entry.text !== text) entry.text = text
        filling = false
    }
    onItemIdChanged: fill()
    Component.onCompleted: fill()
    Connections { target: app.itemActions; function onChanged() { box.fill() } }

    visible: actions.length > 0
    height: column.implicitHeight + Look.l * 2
    radius: Look.cardRadius
    color: "transparent"
    border.color: Look.line

    ColumnLayout {
        id: column
        x: Look.l
        y: Look.l
        width: parent.width - Look.l * 2
        spacing: Look.s
        Words { text: "Your comment"; quiet: true; small: true }
        EntryArea {
            id: entry
            Layout.fillWidth: true
            area.objectName: "itemText"
            area.Accessible.name: "Your comment"
            area.onTextChanged: if (!box.filling && box.boundId !== "") app.itemActions.setDraft(box.boundId, area.text)
        }
        Words {
            objectName: "itemBlocked"
            visible: box.blocked !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: box.blocked
            quiet: true
        }
        Flow {
            Layout.fillWidth: true
            layoutDirection: Qt.RightToLeft
            spacing: Look.s
            // Right to left: the last action, the usual one, is at the right end.
            Repeater {
                model: box.actions.slice().reverse()
                ActionButton {
                    id: send
                    required property var modelData
                    required property int index
                    objectName: "itemAction_" + modelData.id
                    text: app.plainText(modelData.label)
                    highlighted: index === 0
                    enabled: box.busy === "" && !box.drafting && modelData.blocked === "" && (modelData.input !== "text" || entry.text.trim() !== "")
                    onClicked: app.itemActions.act(box.itemId, modelData.id)
                }
            }
            ActionButton {
                objectName: "itemDraft"
                visible: box.blocked === ""
                enabled: !box.drafting && box.busy === ""
                text: box.drafting ? "Writing\u2026" : "Draft with " + box.writer
                icon.name: "document-edit"
                kind: "ghost"
                onClicked: app.itemActions.draftComment(box.itemId)
            }
        }
    }
}
