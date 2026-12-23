import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// Small state label. `state` is the wire value (waiting_on_me, running, ...).
Rectangle {
    id: chip
    property string state
    property string label
    /// The turn ended and nothing is asked: teal.
    property bool finishedTurn: false
    readonly property bool waiting: state === "waiting_on_me"
    implicitHeight: text.implicitHeight + Kirigami.Units.smallSpacing
    implicitWidth: text.implicitWidth + Kirigami.Units.largeSpacing * 1.6
    radius: height / 2
    color: waiting ? Brand.askMark(finishedTurn)
         : state === "failed" ? Kirigami.Theme.negativeBackgroundColor
         : state === "review" ? Qt.rgba(Brand.infoBlue.r, Brand.infoBlue.g, Brand.infoBlue.b, 0.22)
         : state === "done" ? Kirigami.Theme.alternateBackgroundColor
         : Kirigami.Theme.positiveBackgroundColor
    QQC2.Label {
        textFormat: Text.PlainText
        id: text
        anchors.centerIn: parent
        width: Math.min(implicitWidth, chip.width - Kirigami.Units.largeSpacing)
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
        text: chip.label
        font: { const f = Kirigami.Theme.smallFont; f.bold = true; return f }
        color: chip.waiting ? Brand.carbon : Kirigami.Theme.textColor
    }
}
