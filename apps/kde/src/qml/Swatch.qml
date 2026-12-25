import QtQuick

/// A small coloured square or dot. `mark` is "#RRGGBB", or one of positive, info, negative and neutral, which follow the
/// colour scheme. `strength` lightens it (0 to 1) for the parts of one model's tokens.
Rectangle {
    id: swatch
    property string mark
    property real strength: 1
    property bool round: false
    readonly property color resolved: mark.charAt(0) === "#" ? mark
        : mark === "positive" ? Look.toneDot("good")
        : mark === "info" ? Look.toneDot("info")
        : mark === "negative" ? Look.toneDot("bad")
        : Look.toneDot("")
    implicitWidth: Look.size(9)
    implicitHeight: implicitWidth
    radius: round ? width / 2 : 2
    color: Qt.alpha(resolved, strength)
    Accessible.ignored: true
}
