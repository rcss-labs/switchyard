import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The open panel, laid over the right side of the terminal area: it covers the terminal and never pushes it.
/// The terminal is a widget above the QML scene, so it is cut back by `covered` to let the panel show.
Item {
    id: layer
    objectName: "panelLayer"
    /// The panels there are: { name, title, icon, width, content }.
    property var panels: []
    property var agent: ({})

    /// 0 when the desktop has its animations off.
    property int slideDuration: Kirigami.Units.longDuration
    readonly property var current: panels.find(p => p.name === app.panel) || null
    /// The one drawn: it stays while the panel slides out.
    property var shown: null
    onCurrentChanged: if (current) shown = current
    property real reveal: current ? 1 : 0
    Behavior on reveal {
        enabled: layer.slideDuration > 0
        NumberAnimation { duration: layer.slideDuration; easing.type: Easing.OutCubic }
    }
    /// The panel takes the whole terminal area. Every opening starts at the side again.
    property bool filled: false
    readonly property string openName: current ? current.name : ""
    onOpenNameChanged: if (openName !== "") filled = false
    readonly property real panelWidth: shown ? (filled && shown.fills === true ? width : Math.min(shown.width, width)) : 0
    /// How much of the area the panel covers now, from the right.
    readonly property real covered: Math.round(reveal * panelWidth)

    clip: true

    FocusScope {
        id: card
        objectName: "agentPanel"
        visible: layer.reveal > 0
        x: layer.width - layer.covered
        width: layer.panelWidth
        height: layer.height
        // Only reached while the keyboard is in the panel; in the terminal, Escape is the agent's.
        // The details of a worker's box close first.
        Keys.onEscapePressed: app.panel === "workers" && app.workers.selected !== "" ? app.workers.select("") : app.closePanel()

        Rectangle { anchors.fill: parent; color: Look.page }
        // Clicks and the wheel stop here and never reach the terminal area underneath.
        MouseArea { anchors.fill: parent; acceptedButtons: Qt.AllButtons; onWheel: (wheel) => wheel.accepted = true }

        ColumnLayout {
            anchors.fill: parent
            spacing: 0
            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: Look.l
                Layout.rightMargin: Look.m
                Layout.preferredHeight: Look.size(52)
                spacing: Look.xs
                Words {
                    objectName: "panelTitle"
                    text: layer.shown ? layer.shown.title : ""
                    font.pixelSize: Look.size(16)
                    font.weight: Font.DemiBold
                    Layout.fillWidth: true
                    Accessible.role: Accessible.Heading
                    Accessible.name: text
                }
                ActionButton {
                    objectName: "panelFill"
                    kind: "ghost"
                    // Only where there is something left to fill.
                    visible: !!layer.shown && layer.shown.fills === true && layer.width > layer.shown.width
                    icon.name: layer.filled ? "view-restore" : "view-fullscreen"
                    tip: layer.filled ? "Back to the side" : "Fill the terminal area"
                    onClicked: layer.filled = !layer.filled
                }
                ActionButton {
                    objectName: "panelClose"
                    kind: "ghost"
                    icon.name: "window-close"
                    tip: "Close panel"
                    onClicked: app.closePanel()
                }
            }
            Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
            Loader {
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                active: card.visible
                sourceComponent: layer.shown ? layer.shown.content : null
            }
        }

        // Sees a click before what is in the panel does, takes the keyboard into the panel and lets the click go on.
        MouseArea {
            anchors.fill: parent
            onPressed: (mouse) => { card.forceActiveFocus(Qt.MouseFocusReason); mouse.accepted = false }
        }
        Rectangle { anchors { left: parent.left; top: parent.top; bottom: parent.bottom } width: 1; color: Look.line }
    }
}
