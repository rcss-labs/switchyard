import QtQuick
import QtQuick.Templates as T
import QtQuick.Controls as QQC2

/// Every button: `kind` is "primary" (one on a page), "normal", "ghost" (no border), "link" (underlined words) or "danger". Without a text it is a
/// square with its icon, and `tip` says what it does.
T.Button {
    id: b
    property string kind: "normal"
    property string tip: ""
    readonly property color ink: kind === "primary" ? Brand.carbon : kind === "danger" ? Look.toneInk("bad") : kind === "link" ? Look.toneInk("attention") : Look.ink
    implicitHeight: Look.control
    implicitWidth: text === "" ? Look.control : row.implicitWidth + Look.size(28)
    hoverEnabled: true
    opacity: enabled ? 1 : 0.45
    Accessible.name: text || tip
    QQC2.ToolTip.visible: hovered && tip !== ""
    QQC2.ToolTip.delay: 500
    QQC2.ToolTip.text: typeof app !== "undefined" && app ? app.plainText(tip) : tip // it may hold a name from outside
    Accessible.role: Accessible.Button
    contentItem: Item {
        Row {
            id: row
            anchors.centerIn: parent
            spacing: 8
            Glyph { visible: b.icon.name !== ""; source: b.icon.name; size: 16; color: b.ink; anchors.verticalCenter: parent.verticalCenter }
            Words { visible: b.text !== ""; text: b.text; color: b.ink; font.underline: b.kind === "link"; font.weight: b.kind === "primary" ? Font.DemiBold : Font.Medium; anchors.verticalCenter: parent.verticalCenter }
        }
    }
    background: Rectangle {
        radius: Look.radius
        color: b.kind === "primary" ? (b.down ? "#D96700" : b.hovered ? "#FF8717" : Brand.signalOrange)
             : b.down || b.checked ? Look.pick : b.hovered ? Look.hover : b.kind === "ghost" || b.kind === "link" ? "transparent" : Look.card
        border.width: b.kind === "normal" || b.kind === "danger" ? 1 : 0
        border.color: Look.edge
        Rectangle { anchors.fill: parent; anchors.margins: -3; radius: Look.radius + 3; color: "transparent"; border.width: 2; border.color: Look.focus; visible: b.visualFocus }
    }
}
