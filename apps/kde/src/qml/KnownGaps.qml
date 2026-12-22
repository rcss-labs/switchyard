import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// A short heading and one sentence per entry, quiet but visible. Takes no space when the list is empty or missing.
/// Used for what the sandbox cannot cover (the default) and for what runs outside the policy.
ColumnLayout {
    id: root
    property var gaps: []
    property string heading: "Not covered by the sandbox"
    property string hint: ""
    property string iconName: "dialog-information"
    property bool mono: false
    readonly property var shown: root.gaps && root.gaps.length !== undefined ? Array.prototype.slice.call(root.gaps) : []
    visible: shown.length > 0
    spacing: Kirigami.Units.smallSpacing
    RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Kirigami.Icon { source: root.iconName; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth; opacity: 0.7 }
        QQC2.Label { textFormat: Text.PlainText; text: root.heading; font: Kirigami.Theme.smallFont; opacity: 0.8 }
    }
    QQC2.Label {
        textFormat: Text.PlainText
        visible: root.hint !== ""
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.iconSizes.small + Kirigami.Units.smallSpacing
        text: root.hint
        wrapMode: Text.Wrap
        font: Kirigami.Theme.smallFont
        opacity: 0.75
    }
    Repeater {
        model: root.shown
        QQC2.Label {
            required property string modelData
            required property int index
            objectName: root.objectName + "Text" + index
            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.iconSizes.small + Kirigami.Units.smallSpacing
            text: modelData
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            font: Kirigami.Theme.smallFont
            Component.onCompleted: if (root.mono) font.family = "monospace"
            opacity: 0.75
        }
    }
}
