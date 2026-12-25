pragma Singleton
import QtQuick

// docs/design.md section 21. Text on Signal Orange is always Carbon Black, never white.
QtObject {
    readonly property color graphite: "#242424"
    readonly property color signalOrange: "#F57400"
    readonly property color offWhite: "#FAF9F6"
    readonly property color carbon: "#111111"
    /// Orange text on a light background.
    readonly property color orangeText: "#A84F00"
    /// A finished turn is teal wherever a question would be orange; as a fill it takes Carbon Black text.
    readonly property color teal: "#14B8A6"
    /// Teal text on the scheme's background.
    function tealInk(dark) { return dark ? "#2DD4BF" : "#0F766E" }
    /// Informational banners stay blue so they do not compete with the primary button.
    readonly property color infoBlue: "#2B6CB0"
    /// The bar of a waiting agent and its dropdown, as in the Mac app: orange, teal for a finished turn. `dark` is
    /// the colour scheme's.
    function askMark(finished) { return finished ? teal : signalOrange }
    function ask(dark, finished) {
        if (finished)
            return dark ? { fill: "#15302C", box: "#0F211E", text: "#FAF9F6", quiet: "#AFD3CC", accent: "#2DD4BF", edge: "#2F5A52" }
                        : { fill: "#E3F6F3", box: "#FFFFFF", text: "#111111", quiet: "#33544F", accent: "#0F766E", edge: "#B4DED7" }
        return dark ? { fill: "#34261A", box: "#1F1812", text: "#FAF9F6", quiet: "#D3C2AF", accent: "#FFA14D", edge: "#5A4531" }
                    : { fill: "#FDEEDF", box: "#FFFFFF", text: "#111111", quiet: "#5A4636", accent: "#8F4300", edge: "#E8CDB0" }
    }
    /// The colour of a chip of an inbox item by its tone; `plain` is for a neutral one.
    function tone(dark, name, plain) {
        if (name === "attention") return dark ? "#FFA14D" : orangeText
        if (name === "good") return dark ? "#6FD68A" : "#1C6B30"
        if (name === "bad") return dark ? "#FF8F85" : "#B3261E"
        if (name === "info") return dark ? "#8FC0F5" : "#1F5A96"
        return plain
    }
    /// The colours a project can have (projects.set_color). None is orange, teal or red, which mean something.
    readonly property var projectColorNames: ["blue", "purple", "pink", "yellow", "green", "brown", "indigo", "grey"]
    function projectColor(name) {
        const colors = { blue: "#3B82F6", purple: "#8B5CF6", pink: "#EC4899", yellow: "#EAB308",
                         green: "#22A355", brown: "#9A6B43", indigo: "#4F46E5", grey: "#8A8F98" }
        return colors[name] || "transparent"
    }
    /// State words and shapes, readable on both backgrounds (the Mac's ConnectorPalette).
    function status(dark) {
        return dark ? { ok: "#6FD68A", problem: "#FFA14D", quiet: "#BDBDC2" } : { ok: "#1C6B30", problem: "#A23B00", quiet: "#55555A" }
    }
    /// Failures the disconnected page says by itself.
    function saidByThePage(text) { return text === "Connection to Switchyard Core was lost" || text === "Not connected to Switchyard Core" }
    /// Number of open dialogs. The terminal widget sits above the QML scene, so it hides while one is open.
    property int overlayCount: 0
}
