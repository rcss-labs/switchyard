import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// Neutral label for agent kind, host and policy.
Rectangle {
    property alias text: label.text
    property alias iconName: icon.source
    implicitHeight: Math.max(Kirigami.Units.iconSizes.small, label.implicitHeight) + Kirigami.Units.smallSpacing
    implicitWidth: row.implicitWidth + Kirigami.Units.largeSpacing
    radius: Kirigami.Units.cornerRadius
    color: Kirigami.Theme.alternateBackgroundColor
    border.width: 1
    border.color: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.15)
    Row {
        id: row
        anchors.centerIn: parent
        spacing: Kirigami.Units.smallSpacing
        Kirigami.Icon { id: icon; visible: source != ""; width: Kirigami.Units.iconSizes.small; height: width; anchors.verticalCenter: parent.verticalCenter }
        QQC2.Label { id: label; textFormat: Text.PlainText; font: Kirigami.Theme.smallFont; anchors.verticalCenter: parent.verticalCenter }
    }
}
