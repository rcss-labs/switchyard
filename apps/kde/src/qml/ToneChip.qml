import QtQuick

/// A status, priority or label of an inbox item, coloured by what it means.
Rectangle {
    id: chip
    property string text
    property string tone: "neutral"
    /// On a highlighted row: a ground of its own, so the colour stays readable.
    property bool solid: false
    readonly property bool toned: tone !== "" && tone !== "neutral"
    readonly property color ink: Look.toneInk(tone)
    implicitWidth: Math.ceil(label.implicitWidth) + Look.l // whole, or a layout cuts the last letter
    implicitHeight: label.implicitHeight + Look.xs
    radius: height / 2
    readonly property color wash: toned ? Look.toneWash(tone) : Qt.alpha(Look.ink, 0.07)
    color: solid ? Qt.tint(Look.page, wash) : wash
    Words {
        id: label
        anchors.centerIn: parent
        width: Math.min(implicitWidth, Math.max(0, chip.width - Look.s))
        text: chip.text // from outside: never markup
        color: chip.ink
        small: true
        font.weight: chip.toned ? Font.DemiBold : Font.Normal
    }
}
