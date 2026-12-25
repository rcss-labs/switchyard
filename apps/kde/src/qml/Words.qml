import QtQuick

/// Plain text in the app's colours: `quiet` for what is secondary, `small` for captions.
Text {
    property bool quiet: false
    property bool small: false
    textFormat: Text.PlainText
    color: quiet ? Look.quiet : Look.ink
    font.pixelSize: small ? Look.small : Look.text
    elide: wrapMode === Text.NoWrap ? Text.ElideRight : Text.ElideNone
    lineHeight: wrapMode === Text.NoWrap ? 1 : 1.15
}
