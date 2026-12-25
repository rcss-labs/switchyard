import QtQuick

/// Words with a command in them: the command is in the monospace font, and each part wraps where there is no room.
/// `after` closes the sentence, in the font of `before`. All of them stand on one line of writing.
Flow {
    id: line
    property string before
    property string command
    property string after
    property color color: Look.ink
    property bool quiet: false
    readonly property string text: before + " " + command + after
    spacing: Look.xs
    Accessible.role: Accessible.StaticText
    Accessible.name: text
    // The two fonts rise differently: the lower one is moved down to the other.
    FontMetrics { id: plain; font: lead.font }
    FontMetrics { id: mono; font: code.font }
    Words {
        id: lead
        text: line.before
        color: line.quiet ? Look.quiet : line.color
        topPadding: Math.max(0, mono.ascent - plain.ascent)
        width: Math.min(implicitWidth, line.width)
        wrapMode: Text.Wrap
        Accessible.ignored: true
    }
    Row {
        Words {
            id: code
            text: line.command
            color: line.quiet ? Look.quiet : line.color
            font.family: "monospace"
            topPadding: Math.max(0, plain.ascent - mono.ascent)
            width: Math.min(implicitWidth, line.width - (end.visible ? end.implicitWidth : 0))
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        Words {
            id: end
            visible: text !== ""
            text: line.after
            color: line.quiet ? Look.quiet : line.color
            anchors.baseline: code.baseline
            Accessible.ignored: true
        }
    }
}
