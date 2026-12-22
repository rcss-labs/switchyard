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
    /// Informational banners (plan ready) stay blue so they do not compete with approvals.
    readonly property color infoBlue: "#2B6CB0"
    /// Number of open dialogs. The terminal widget sits above the QML scene, so it hides while one is open.
    property int overlayCount: 0
}
