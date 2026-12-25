import QtQuick

/// Small state label. `state` is the wire value (waiting_on_me, running, ...).
Rectangle {
    id: chip
    property string state
    property string label
    /// The turn ended and nothing is asked: teal.
    property bool finishedTurn: false
    readonly property bool waiting: state === "waiting_on_me"
    implicitHeight: Look.size(24)
    implicitWidth: text.implicitWidth + Look.xl
    radius: height / 2
    color: waiting ? Brand.askMark(finishedTurn)
         : state === "failed" ? Look.toneWash("bad")
         : state === "review" ? Look.toneWash("info")
         : state === "done" ? Look.hover
         : Look.toneWash("good")
    Words {
        id: text
        anchors.centerIn: parent
        width: Math.min(implicitWidth, chip.width - Look.l)
        horizontalAlignment: Text.AlignHCenter
        small: true
        text: chip.label
        font.weight: Font.DemiBold
        color: chip.waiting ? Brand.carbon : Look.ink
    }
}
