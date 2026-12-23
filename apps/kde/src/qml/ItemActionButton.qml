import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// One thing to do with an item that needs no text: a plain button, a status to choose, a person to assign.
QQC2.Button {
    id: button
    required property var doing
    required property var item
    readonly property bool busy: app.itemActions.revision >= 0 && app.itemActions.busy(item.id) !== ""

    /// The item the open menu is for, whatever is shown by the time of the click in it.
    property string targetId: ""
    objectName: "itemAction_" + doing.id
    enabled: !busy && doing.blocked === ""
    text: doing.id === "status" && item.status ? app.plainText(item.status) : app.plainText(doing.label)
    icon.name: doing.input === "choice" || doing.input === "person" ? "arrow-down" : ""
    onClicked: {
        targetId = item.id
        if (doing.input === "choice") choices.popup(button, 0, button.height)
        else if (doing.input === "person") people.open()
        else {
            if (doing.id === "done") app.putAway([item.id]) // it puts the item away
            app.itemActions.act(item.id, doing.id)
        }
    }

    QQC2.Menu {
        id: choices
        Repeater {
            model: button.doing.input === "choice" ? button.doing.options : []
            QQC2.MenuItem {
                required property var modelData
                objectName: "itemOption_" + modelData.value
                // One that needs more than a choice is done at the source.
                text: app.plainText(modelData.label) + (modelData.url ? "  \u2197" : "")
                checkable: true
                checked: modelData.label === button.item.status
                onTriggered: {
                    checked = Qt.binding(() => modelData.label === button.item.status)
                    if (modelData.url) app.openWebLink(modelData.url)
                    else app.itemActions.act(button.targetId, button.doing.id, modelData.value)
                }
            }
        }
    }

    QQC2.Popup {
        id: people
        y: button.height
        width: Kirigami.Units.gridUnit * 16
        padding: Kirigami.Units.smallSpacing
        focus: true
        onOpened: { search.text = ""; app.itemActions.searchPeople(button.targetId, ""); search.forceActiveFocus() }
        function choose(value) {
            close()
            app.itemActions.act(button.targetId, button.doing.id, value)
        }
        ColumnLayout {
            width: parent.width
            spacing: 0
            Repeater {
                model: button.doing.input === "person" ? button.doing.options : []
                QQC2.ItemDelegate {
                    required property var modelData
                    objectName: "itemOption_" + modelData.value
                    Layout.fillWidth: true
                    text: app.plainText(modelData.label)
                    onClicked: people.choose(modelData.value)
                }
            }
            QQC2.TextField {
                id: search
                objectName: "personSearch"
                Layout.fillWidth: true
                placeholderText: "Search by name"
                // What was found for the text before goes at once, and an answer for it is not taken any more.
                onTextChanged: { app.itemActions.searchPeople(button.targetId, ""); wait.restart() }
                Timer { id: wait; interval: 250; onTriggered: app.itemActions.searchPeople(button.targetId, search.text) }
            }
            QQC2.Label {
                objectName: "personError"
                visible: text !== ""
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: app.itemActions.peopleError
                color: Kirigami.Theme.negativeTextColor
            }
            Repeater {
                model: app.itemActions.people
                QQC2.ItemDelegate {
                    required property var modelData
                    objectName: "person_" + modelData.id
                    Layout.fillWidth: true
                    text: app.plainText(modelData.name)
                    onClicked: people.choose(modelData.id)
                }
            }
        }
    }
}
