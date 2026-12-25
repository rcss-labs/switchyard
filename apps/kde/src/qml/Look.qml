pragma Singleton
import QtQuick

/// The one set of sizes and colours of the app (docs/superpowers/specs/2026-12-25-kde-look-design.md). Colours with a
/// meaning (orange for a question, teal for a finished turn) are Brand's.
QtObject {
    /// Set by Main.qml from the colour scheme in use.
    property bool dark: false

    readonly property int xs: 4
    readonly property int s: 8
    readonly property int m: 12
    readonly property int l: 16
    readonly property int xl: 24
    readonly property int radius: 6
    readonly property int cardRadius: 10

    /// Sizes are given for a 10 pt system font and grow with it.
    readonly property real scale: Application.font.pointSize > 0 ? Application.font.pointSize / 10 : 1
    function size(px) { return Math.round(px * scale) }
    readonly property int text: size(14)
    readonly property int small: size(12)
    readonly property int control: size(34)
    readonly property int header: size(76)

    readonly property color page: dark ? "#1D1D1C" : "#FFFFFF"
    readonly property color side: dark ? "#161615" : "#F5F4F0"
    readonly property color card: dark ? "#262625" : "#FFFFFF"
    readonly property color line: dark ? "#383836" : "#E4E2DC"
    readonly property color edge: dark ? "#6A6963" : "#A8A59B"
    readonly property color ink: dark ? "#F3F2EF" : "#1C1C1A"
    readonly property color quiet: dark ? "#ABA9A2" : "#5F5D57"
    readonly property color hover: dark ? "#2C2C2A" : "#ECEAE4"
    readonly property color pick: dark ? "#383734" : "#E2DFD7"
    readonly property color focus: dark ? "#6FB1FF" : "#2B6CB0"

    /// Text in the colour of a tone: "attention", "good", "bad", "info", "teal"; anything else is quiet.
    function toneInk(tone) {
        if (tone === "teal") return Brand.tealInk(dark)
        return Brand.tone(dark, tone, quiet)
    }
    /// A dot or a bar in the colour of a tone.
    function toneDot(tone) {
        if (tone === "attention") return Brand.signalOrange
        if (tone === "teal") return Brand.teal
        if (tone === "good") return Qt.color("#2FA45A")
        if (tone === "bad") return Qt.color("#D93F33")
        if (tone === "info") return Brand.infoBlue
        return dark ? Qt.color("#77756F") : Qt.color("#A5A29A")
    }
    /// A quiet background in the colour of a tone.
    function toneWash(tone) { return tone ? Qt.alpha(toneDot(tone), dark ? 0.18 : 0.12) : hover }
}
