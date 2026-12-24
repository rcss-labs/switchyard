import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The thin strip right of the terminal: one icon for each panel.
Rectangle {
    id: strip
    objectName: "panelStrip"
    /// The panels there are: { name, title, icon }.
    property var panels: []

    Kirigami.Theme.colorSet: Kirigami.Theme.Window
    Kirigami.Theme.inherit: false
    color: Kirigami.Theme.backgroundColor
    implicitWidth: column.implicitWidth + Kirigami.Units.smallSpacing * 2

    Kirigami.Separator { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } }

    ColumnLayout {
        id: column
        anchors { top: parent.top; horizontalCenter: parent.horizontalCenter; topMargin: Kirigami.Units.smallSpacing }
        spacing: Kirigami.Units.smallSpacing
        Repeater {
            model: strip.panels
            QQC2.ToolButton {
                id: button
                required property var modelData
                /// The name, shown on hover. A native tooltip: the terminal widget lies over everything QML draws beside it.
                readonly property string toolTipText: modelData.title
                objectName: "panelButton-" + modelData.name
                icon.name: modelData.icon
                text: modelData.title
                Accessible.name: modelData.title
                display: QQC2.AbstractButton.IconOnly
                checkable: true
                Binding on checked { value: app.panel === button.modelData.name }
                // A click leaves the keyboard with the agent; with the keyboard it stays where it is.
                focusPolicy: Qt.TabFocus
                onClicked: {
                    app.togglePanel(modelData.name)
                    if (!visualFocus) terminals.focusTerminal()
                }
                // The pull request waits for the owner.
                Rectangle {
                    objectName: "panelMark-" + button.modelData.name
                    visible: button.modelData.name === "pull" && app.pulls.revision >= 0 && app.pulls.needsOwner(app.selectedAgentId)
                    anchors { top: parent.top; right: parent.right; margins: 2 }
                    width: Kirigami.Units.smallSpacing * 2
                    height: width
                    radius: width / 2
                    color: Brand.signalOrange
                }
                onHoveredChanged: {
                    if (hovered) { const at = mapToGlobal(0, 0); terminals.showToolTip(toolTipText, at.x, at.y) }
                    else terminals.hideToolTip()
                }
            }
        }
    }
}
