import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Switchyard.Native

/// The agent and everything that works for it, as boxes joined by lines
/// (docs/superpowers/specs/2026-12-23-workers-diagram-design.md). app.workers lays it out; this draws it.
ColumnLayout {
    id: tab
    spacing: 0
    readonly property var wc: app.workers
    readonly property string message: wc.phase === "unsupported" ? "Switchyard cannot show the workers of this agent: its logs are missing or in a format it does not know."
        : wc.phase === "coreTooOld" ? "This version of Core does not report workers. Update Switchyard to see them."
        : wc.phase === "failed" ? "The workers could not be read: " + wc.error : ""

    Item {
        id: area
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        // The picture keeps clear of the zoom buttons, so that no box lies under them.
        readonly property real free: height - (tab.wc.selected === "" ? zoomBar.height + Kirigami.Units.largeSpacing * 2 : 0)
        onWidthChanged: tab.wc.setViewSize(width, free)
        onFreeChanged: tab.wc.setViewSize(width, free)
        Component.onCompleted: tab.wc.setViewSize(width, free)

        QQC2.BusyIndicator {
            anchors.centerIn: parent
            visible: tab.wc.phase === "loading"
            running: visible
        }
        QQC2.Label {
            anchors.centerIn: parent
            width: Math.min(parent.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 22)
            visible: tab.message !== ""
            text: tab.message
            textFormat: Text.PlainText
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            opacity: 0.8
        }

        Item {
            id: diagram
            anchors.fill: parent
            visible: tab.wc.phase === "loaded"
            /// The box under the pointer.
            property string hovered: ""

            WorkerLines {
                anchors.fill: parent
                source: tab.wc
                color: Qt.alpha(Kirigami.Theme.textColor, 0.35)
                runningColor: Kirigami.Theme.highlightColor
            }

            // Drag moves the picture; a click without a drag opens the box it lands on.
            MouseArea {
                id: pointer
                anchors.fill: parent
                hoverEnabled: true
                preventStealing: true
                cursorShape: dragging ? Qt.ClosedHandCursor : diagram.hovered !== "" ? Qt.PointingHandCursor : Qt.ArrowCursor
                property point from
                property point last
                property bool dragging: false
                onPressed: (mouse) => { from = Qt.point(mouse.x, mouse.y); last = from; dragging = false }
                onPositionChanged: (mouse) => {
                    if (pressed) {
                        if (!dragging && Math.hypot(mouse.x - from.x, mouse.y - from.y) < 4) return
                        dragging = true
                        tab.wc.pan(mouse.x - last.x, mouse.y - last.y)
                        last = Qt.point(mouse.x, mouse.y)
                    }
                    diagram.hovered = dragging ? "" : tab.wc.boxAt(mouse.x, mouse.y)
                }
                onReleased: (mouse) => {
                    const id = dragging ? "" : tab.wc.boxAt(mouse.x, mouse.y)
                    dragging = false
                    if (id !== "") tab.wc.select(id)
                }
                onExited: diagram.hovered = ""
                // Ctrl with the wheel zooms, as everywhere on this desktop; the wheel alone and two fingers move.
                onWheel: (wheel) => {
                    if (wheel.modifiers & Qt.ControlModifier) tab.wc.zoomAround(Math.pow(1.25, wheel.angleDelta.y / 120), wheel.x, wheel.y)
                    else if (wheel.pixelDelta.x !== 0 || wheel.pixelDelta.y !== 0) tab.wc.pan(wheel.pixelDelta.x, wheel.pixelDelta.y)
                    else tab.wc.pan(wheel.angleDelta.x / 2, wheel.angleDelta.y / 2)
                }
            }
            PinchHandler {
                target: null
                property real before: 1
                onActiveChanged: before = 1
                onActiveScaleChanged: {
                    if (!active) return
                    tab.wc.zoomAround(activeScale / before, centroid.position.x, centroid.position.y)
                    before = activeScale
                }
            }

            Item {
                x: tab.wc.offset.x
                y: tab.wc.offset.y
                scale: tab.wc.scale
                transformOrigin: Item.TopLeft

                Repeater {
                    model: tab.wc.boxes
                    delegate: Item {
                        id: box
                        required property string boxId
                        required property string title
                        required property string subtitle
                        required property string status
                        required property string workerState
                        required property string kind
                        required property string accessibleName
                        required property bool fold
                        required property real boxX
                        required property real boxY
                        readonly property bool done: workerState === "done"
                        readonly property bool live: workerState === "running" || workerState === "waiting"
                        readonly property bool selected: tab.wc.selected === boxId
                        objectName: "workerBox-" + boxId
                        x: boxX
                        y: boxY
                        width: 208
                        height: 66
                        activeFocusOnTab: !fold
                        Keys.onReturnPressed: tab.wc.select(boxId)
                        Keys.onSpacePressed: tab.wc.select(boxId)
                        Accessible.role: fold ? Accessible.StaticText : Accessible.Button
                        Accessible.name: accessibleName
                        Accessible.description: fold ? "" : "Shows the task and the latest steps"
                        Accessible.onPressAction: if (!fold) tab.wc.select(boxId)

                        // "+N finished": dashed, and nothing to click.
                        Canvas {
                            anchors.fill: parent
                            visible: box.fold
                            property color line: Qt.alpha(Kirigami.Theme.textColor, 0.35)
                            onLineChanged: requestPaint()
                            onPaint: {
                                const c = getContext("2d")
                                c.reset()
                                if (!box.fold) return
                                c.strokeStyle = line
                                c.setLineDash([4, 3])
                                c.beginPath()
                                c.roundedRect(0.5, 0.5, width - 1, height - 1, 8, 8)
                                c.stroke()
                            }
                        }
                        QQC2.Label {
                            anchors.centerIn: parent
                            visible: box.fold
                            text: box.title
                            textFormat: Text.PlainText
                            renderType: Text.QtRendering
                            font.pixelSize: 12
                            opacity: 0.75
                        }

                        // A box stands out from the panel; a finished one steps back and keeps only its outline.
                        Rectangle {
                            visible: !box.fold
                            anchors.fill: parent
                            radius: 8
                            Kirigami.Theme.colorSet: Kirigami.Theme.View
                            Kirigami.Theme.inherit: false
                            color: box.done ? "transparent" : Kirigami.Theme.backgroundColor
                            border.width: box.selected || box.activeFocus ? 2 : 1
                            border.color: box.selected || box.activeFocus ? Kirigami.Theme.highlightColor : Qt.alpha(Kirigami.Theme.textColor, box.done ? 0.14 : 0.3)
                            Rectangle {
                                anchors.fill: parent
                                radius: parent.radius
                                visible: diagram.hovered === box.boxId
                                color: Qt.alpha(Kirigami.Theme.textColor, 0.06)
                            }
                            WorkerMark {
                                objectName: "workerMark-" + box.boxId
                                x: 9
                                y: 10
                                width: 12
                                height: 12
                                workerState: box.workerState
                                kind: box.kind
                                color: box.workerState === "failed" ? Kirigami.Theme.negativeTextColor
                                    : box.workerState === "waiting" ? (box.boxId === "main" && app.selectedAgent.finishedTurn === true ? Brand.teal : Kirigami.Theme.neutralTextColor)
                                    : box.workerState === "running" ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
                            }
                            Column {
                                x: 27
                                width: parent.width - x - 9
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 1
                                QQC2.Label {
                                    width: parent.width
                                    text: box.title
                                    textFormat: Text.PlainText
                                    renderType: Text.QtRendering
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                    font.pixelSize: 13
                                    font.bold: !box.done
                                    color: box.done ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.textColor
                                }
                                QQC2.Label {
                                    width: parent.width
                                    text: box.subtitle
                                    textFormat: Text.PlainText
                                    renderType: Text.QtRendering
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                    font.pixelSize: 11
                                    color: Kirigami.Theme.disabledTextColor
                                }
                                QQC2.Label {
                                    width: parent.width
                                    text: box.status
                                    textFormat: Text.PlainText
                                    renderType: Text.QtRendering
                                    elide: Text.ElideRight
                                    maximumLineCount: 1
                                    font.pixelSize: 11
                                    color: box.live ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor
                                }
                            }
                        }
                        QQC2.ToolTip.text: app.plainText(title)
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        QQC2.ToolTip.visible: !fold && diagram.hovered === boxId && !pointer.pressed
                    }
                }
            }

            QQC2.Label {
                visible: tab.wc.alone
                x: tab.wc.offset.x + (tab.wc.mainFrame.x + tab.wc.mainFrame.width / 2) * tab.wc.scale - width / 2
                y: tab.wc.offset.y + (tab.wc.mainFrame.y + tab.wc.mainFrame.height) * tab.wc.scale + Kirigami.Units.gridUnit
                text: "No subagents or background work yet."
                textFormat: Text.PlainText
                opacity: 0.75
            }

            Rectangle {
                id: zoomBar
                objectName: "workerZoomBar"
                visible: tab.wc.selected === ""
                anchors { right: parent.right; bottom: parent.bottom; margins: Kirigami.Units.largeSpacing }
                width: controls.implicitWidth + 2
                height: controls.implicitHeight + 2
                radius: Kirigami.Units.cornerRadius
                color: Kirigami.Theme.backgroundColor
                border.color: Qt.alpha(Kirigami.Theme.textColor, 0.2)
                // Not the diagram underneath: a click between the buttons does nothing.
                MouseArea { anchors.fill: parent }
                RowLayout {
                    id: controls
                    anchors.centerIn: parent
                    spacing: 0
                    QQC2.ToolButton {
                        objectName: "workerZoomOut"
                        icon.name: "zoom-out"
                        text: "Zoom out"
                        Accessible.name: text
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: tab.wc.zoomStep(0.8)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                    }
                    QQC2.ToolButton {
                        objectName: "workerZoomIn"
                        icon.name: "zoom-in"
                        text: "Zoom in"
                        Accessible.name: text
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: tab.wc.zoomStep(1.25)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                    }
                    QQC2.ToolButton {
                        objectName: "workerFit"
                        text: "Fit"
                        Accessible.name: "Fit the whole diagram"
                        onClicked: tab.wc.fitAll()
                        QQC2.ToolTip.text: "Show everything"
                        QQC2.ToolTip.visible: hovered
                    }
                }
            }
        }
    }

    WorkerDetails {
        visible: tab.wc.selected !== "" && tab.wc.phase === "loaded"
        Layout.fillWidth: true
        Layout.fillHeight: false
        Layout.preferredHeight: Math.min(360, tab.height * 0.55)
    }
}
