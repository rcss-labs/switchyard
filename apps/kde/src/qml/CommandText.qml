import QtQuick

/// Words with a command in them: the command is in the monospace font, and each part wraps where there is no room.
Flow {
    id: line
    property string before
    property string command
    property color color: Look.ink
    property bool quiet: false
    readonly property string text: before + " " + command
    spacing: Look.xs
    Accessible.role: Accessible.StaticText
    Accessible.name: text
    Words {
        text: line.before
        color: line.quiet ? Look.quiet : line.color
        width: Math.min(implicitWidth, line.width)
        wrapMode: Text.Wrap
        Accessible.ignored: true
    }
    Words {
        text: line.command
        color: line.quiet ? Look.quiet : line.color
        font.family: "monospace"
        width: Math.min(implicitWidth, line.width)
        wrapMode: Text.Wrap
        Accessible.ignored: true
    }
}
