import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// The eight colours a project can have, or none.
QQC2.Menu {
    id: menu
    /// The project's folder; "" is Scratch.
    property string path
    Repeater {
        model: Brand.projectColorNames.concat([""])
        delegate: QQC2.MenuItem {
            required property string modelData
            objectName: "colour_" + (modelData || "none")
            text: modelData ? modelData.charAt(0).toUpperCase() + modelData.slice(1) : "No colour"
            checkable: true
            checked: app.agents.revision >= 0 && app.projectColor(menu.path) === modelData
            indicator: Rectangle {
                x: Kirigami.Units.smallSpacing
                anchors.verticalCenter: parent.verticalCenter
                width: Kirigami.Units.gridUnit * 0.7
                height: width
                radius: 2
                color: modelData ? Brand.projectColor(modelData) : "transparent"
                border.width: parent.checked ? 2 : modelData ? 0 : 1
                border.color: Kirigami.Theme.textColor
            }
            leftPadding: Kirigami.Units.gridUnit * 1.6
            onTriggered: app.setProjectColor(menu.path, modelData)
        }
    }
}
