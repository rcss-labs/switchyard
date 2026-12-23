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
    /// Informational banners stay blue so they do not compete with the primary button.
    readonly property color infoBlue: "#2B6CB0"
    /// The orange bar of a waiting agent and its dropdown, as in the Mac app; `dark` is the colour scheme's.
    function ask(dark) {
        return dark ? { fill: "#34261A", box: "#1F1812", text: "#FAF9F6", quiet: "#D3C2AF", accent: "#FFA14D", edge: "#5A4531" }
                    : { fill: "#FDEEDF", box: "#FFFFFF", text: "#111111", quiet: "#5A4636", accent: "#8F4300", edge: "#E8CDB0" }
    }
    /// State words and shapes, readable on both backgrounds (the Mac's ConnectorPalette).
    function status(dark) {
        return dark ? { ok: "#6FD68A", problem: "#FFA14D", quiet: "#BDBDC2" } : { ok: "#1C6B30", problem: "#A23B00", quiet: "#55555A" }
    }
    /// Number of open dialogs. The terminal widget sits above the QML scene, so it hides while one is open.
    property int overlayCount: 0
}
