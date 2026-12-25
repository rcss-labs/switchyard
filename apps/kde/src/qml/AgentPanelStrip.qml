import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Templates as T

/// The strip right of the terminal: an icon with its word for each panel. It scrolls in a low window.
Rectangle {
    id: strip
    objectName: "panelStrip"
    /// The panels there are: { name, title, icon }.
    property var panels: []

    color: Look.side
    implicitWidth: Look.size(72)

    Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: 1; color: Look.line }

    Flickable {
        id: scroll
        objectName: "panelStripScroll"
        anchors.fill: parent
        anchors.leftMargin: 1
        contentWidth: width
        contentHeight: column.implicitHeight + Look.s * 2
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        QQC2.ScrollBar.vertical: ThinBar {}

        Column {
            id: column
            x: Look.xs
            y: Look.s
            width: scroll.width - Look.xs * 2
            spacing: Look.xs
            Repeater {
                model: strip.panels
                T.Button {
                    id: button
                    required property var modelData
                    /// Also shown on hover, natively: the terminal widget lies over everything QML draws beside it.
                    readonly property string toolTipText: modelData.title
                    readonly property color ink: checked ? Look.ink : Look.quiet
                    objectName: "panelButton-" + modelData.name
                    icon.name: modelData.icon
                    text: modelData.title
                    Accessible.name: modelData.title
                    width: column.width
                    implicitHeight: face.implicitHeight + Look.s * 2
                    checkable: true
                    hoverEnabled: true
                    Binding on checked { value: app.panel === button.modelData.name }
                    // A click leaves the keyboard with the agent; with the keyboard it stays where it is.
                    focusPolicy: Qt.TabFocus
                    onClicked: {
                        app.togglePanel(modelData.name)
                        if (!visualFocus) terminals.focusTerminal()
                    }
                    contentItem: Item {
                        Column {
                            id: face
                            anchors.centerIn: parent
                            width: parent.width
                            spacing: Look.xs
                            Glyph { source: button.icon.name; color: button.ink; anchors.horizontalCenter: parent.horizontalCenter }
                            Words {
                                objectName: "panelWord"
                                width: parent.width
                                horizontalAlignment: Text.AlignHCenter
                                // A long word gets smaller letters rather than being cut in two.
                                wrapMode: Text.WordWrap
                                fontSizeMode: Text.HorizontalFit
                                minimumPixelSize: Look.size(8)
                                lineHeight: 1
                                text: button.text
                                color: button.ink
                                font.pixelSize: Look.size(11)
                            }
                        }
                    }
                    background: Rectangle {
                        radius: 8
                        color: button.checked ? Look.pick : button.hovered ? Look.hover : "transparent"
                        border.width: button.visualFocus ? 2 : 0
                        border.color: Look.focus
                    }
                    // The pull request waits for the owner.
                    Rectangle {
                        objectName: "panelMark-" + button.modelData.name
                        visible: button.modelData.name === "pull" && app.pulls.revision >= 0 && app.pulls.needsOwner(app.selectedAgentId)
                        anchors { top: parent.top; right: parent.right; margins: Look.xs }
                        width: Look.s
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
}
