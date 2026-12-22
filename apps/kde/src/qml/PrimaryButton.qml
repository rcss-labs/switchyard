import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Signal Orange button with Carbon Black text (white on #F57400 fails contrast).
QQC2.AbstractButton {
    id: control
    property color fill: Brand.signalOrange
    implicitHeight: Math.max(Kirigami.Units.gridUnit * 1.9, implicitContentHeight + topPadding + bottomPadding)
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    leftPadding: Kirigami.Units.largeSpacing
    rightPadding: Kirigami.Units.largeSpacing
    topPadding: Kirigami.Units.smallSpacing
    bottomPadding: Kirigami.Units.smallSpacing
    hoverEnabled: true
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: text

    contentItem: RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Kirigami.Icon {
            visible: control.icon.name.length > 0
            source: control.icon.name
            color: Brand.carbon
            implicitWidth: Kirigami.Units.iconSizes.small
            implicitHeight: Kirigami.Units.iconSizes.small
        }
        QQC2.Label {
            textFormat: Text.PlainText
            text: control.text
            color: Brand.carbon
            font.bold: true
            elide: Text.ElideRight
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
        }
    }
    background: Rectangle {
        radius: Kirigami.Units.cornerRadius
        color: !control.enabled ? Qt.rgba(control.fill.r, control.fill.g, control.fill.b, 0.45)
             : control.down ? Qt.darker(control.fill, 1.15)
             : control.hovered ? Qt.lighter(control.fill, 1.08) : control.fill
        border.width: control.visualFocus ? 2 : 0
        border.color: Kirigami.Theme.focusColor
    }
}
