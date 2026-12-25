import QtQuick
import QtQuick.Templates as T

/// How far something is; `indeterminate` while that is not known.
T.ProgressBar {
    id: p
    implicitWidth: Look.size(144)
    implicitHeight: 6
    clip: true
    background: Rectangle { radius: 3; color: Look.pick }
    contentItem: Item {
        Rectangle {
            id: done
            height: parent.height
            radius: 3
            color: Brand.signalOrange
            width: p.indeterminate ? parent.width * 0.3 : parent.width * p.visualPosition
            SequentialAnimation on x {
                running: p.indeterminate && p.visible
                loops: Animation.Infinite
                onRunningChanged: if (!running) done.x = 0
                NumberAnimation { from: 0; to: p.width * 0.7; duration: 900; easing.type: Easing.InOutQuad }
                NumberAnimation { from: p.width * 0.7; to: 0; duration: 900; easing.type: Easing.InOutQuad }
            }
        }
    }
}
