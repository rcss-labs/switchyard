import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// What the sandbox cannot cover, one short sentence each. Quiet but visible; takes no space when empty or missing.
/// Core's field name is still to be confirmed ("known_gaps"); it is read in one place, wire.cpp.
ColumnLayout {
    id: root
    property var gaps: []
    readonly property var shown: root.gaps && root.gaps.length !== undefined ? Array.prototype.slice.call(root.gaps) : []
    visible: shown.length > 0
    spacing: Kirigami.Units.smallSpacing
    RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Kirigami.Icon { source: "dialog-information"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth; opacity: 0.7 }
        QQC2.Label { text: "Not covered by the sandbox"; font: Kirigami.Theme.smallFont; opacity: 0.8 }
    }
    Repeater {
        model: root.shown
        QQC2.Label {
            required property string modelData
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.iconSizes.small + Kirigami.Units.smallSpacing
            text: modelData
            wrapMode: Text.Wrap
            font: Kirigami.Theme.smallFont
            opacity: 0.75
        }
    }
}
