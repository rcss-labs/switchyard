import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The text the owner writes on an item, and what can be done with it. The text belongs to the item and stays until it
/// has arrived (app.itemActions).
Rectangle {
    id: box
    required property var item
    /// The item's actions that take a text.
    required property var actions
    readonly property int step: Kirigami.Units.smallSpacing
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
        if (area.text !== text) area.text = text
        filling = false
    }
    onItemIdChanged: fill()
    Component.onCompleted: fill()
    Connections { target: app.itemActions; function onChanged() { box.fill() } }

    visible: actions.length > 0
    height: column.implicitHeight + step * 4
    radius: Kirigami.Units.cornerRadius
    color: Qt.alpha(Kirigami.Theme.textColor, 0.045)

    ColumnLayout {
        id: column
        x: box.step * 3
        y: box.step * 2
        width: parent.width - box.step * 6
        spacing: box.step * 2
        QQC2.Label { text: "Your comment"; font: Kirigami.Theme.smallFont; opacity: 0.7 }
        QQC2.TextArea {
            id: area
            objectName: "itemText"
            Layout.fillWidth: true
            Layout.minimumHeight: Kirigami.Units.gridUnit * 4
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            Accessible.name: "Your comment"
            onTextChanged: if (!box.filling && box.boundId !== "") app.itemActions.setDraft(box.boundId, text)
        }
        QQC2.Label {
            objectName: "itemBlocked"
            visible: box.blocked !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: box.blocked
            opacity: 0.8
        }
        Flow {
            Layout.fillWidth: true
            layoutDirection: Qt.RightToLeft
            spacing: box.step * 2
            // Right to left: the last action, the usual one, is at the right end.
            Repeater {
                model: box.actions.slice().reverse()
                QQC2.Button {
                    id: send
                    required property var modelData
                    required property int index
                    objectName: "itemAction_" + modelData.id
                    text: app.plainText(modelData.label)
                    highlighted: index === 0
                    enabled: box.busy === "" && !box.drafting && modelData.blocked === "" && (modelData.input !== "text" || area.text.trim() !== "")
                    onClicked: app.itemActions.act(box.itemId, modelData.id)
                }
            }
            QQC2.Button {
                objectName: "itemDraft"
                visible: box.blocked === ""
                enabled: !box.drafting && box.busy === ""
                text: box.drafting ? "Writing\u2026" : "Draft with " + box.writer
                icon.name: "document-edit"
                onClicked: app.itemActions.draftComment(box.itemId)
            }
        }
    }
}
