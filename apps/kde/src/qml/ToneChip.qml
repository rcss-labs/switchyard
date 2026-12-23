import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// A status, priority or label of an inbox item, coloured by what it means.
Rectangle {
    id: chip
    property string text
    property string tone: "neutral"
    /// On a highlighted row: a ground of its own, so the colour stays readable.
    property bool solid: false
    readonly property color ink: Brand.tone(Kirigami.Theme.backgroundColor.hslLightness < 0.5, tone, Kirigami.Theme.textColor)
    implicitWidth: Math.ceil(label.implicitWidth) + Kirigami.Units.largeSpacing * 1.5 // whole, or a layout cuts the last letter
    implicitHeight: label.implicitHeight + Kirigami.Units.smallSpacing
    radius: Kirigami.Units.cornerRadius
    readonly property color wash: Qt.alpha(ink, tone === "neutral" ? 0.08 : 0.15)
    color: solid ? Qt.tint(Kirigami.Theme.backgroundColor, wash) : wash
    border.width: 1
    border.color: Qt.alpha(ink, tone === "neutral" ? 0.18 : 0.35)
    QQC2.Label {
        id: label
        anchors.centerIn: parent
        width: Math.min(implicitWidth, Math.max(0, chip.width - Kirigami.Units.largeSpacing))
        elide: Text.ElideRight
        textFormat: Text.PlainText // from outside: never markup
        text: chip.text
        color: chip.ink
        font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.86
        font.bold: chip.tone !== "neutral"
    }
}
