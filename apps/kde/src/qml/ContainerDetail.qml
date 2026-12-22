import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The chosen container, and why Switchyard says it belongs to an agent. Every text in it came from Docker, an image or a
/// Compose file, so it is shown as plain text.
Panel {
    id: detail
    property var machine
    readonly property var info: machine ? machine.containerDetail : ({})
    title: info.name || ""
    trailing: RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Swatch { mark: detail.info.mark || ""; round: true }
        QQC2.Label { textFormat: Text.PlainText; text: detail.info.healthLabel || "" }
    }
    RowLayout {
        Layout.fillWidth: true
        visible: (detail.info.agentId || "") !== ""
        spacing: Kirigami.Units.largeSpacing
        Kirigami.Icon { source: "utilities-terminal-symbolic"; isMask: true; color: Kirigami.Theme.textColor; Layout.preferredWidth: Kirigami.Units.iconSizes.small; Layout.preferredHeight: Kirigami.Units.iconSizes.small }
        QQC2.Label { objectName: "containerAgent"; textFormat: Text.PlainText; text: detail.info.agentName || ""; font.bold: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
        QQC2.Button { objectName: "showAgent"; text: "Show Agent"; onClicked: detail.machine.select(detail.info.agentId) }
    }
    QQC2.Label { objectName: "containerWhy"; textFormat: Text.PlainText; text: detail.info.why || ""; wrapMode: Text.Wrap; Layout.fillWidth: true; opacity: 0.8 }
    Kirigami.Separator { Layout.fillWidth: true }
    Repeater { model: detail.info.facts || []; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
    Kirigami.Separator { Layout.fillWidth: true }
    Repeater {
        model: detail.info.details || []
        ColumnLayout {
            required property var modelData
            Layout.fillWidth: true
            spacing: 1
            QQC2.Label { textFormat: Text.PlainText; text: modelData.name; font: Kirigami.Theme.smallFont; opacity: 0.7 }
            Repeater {
                model: modelData.values
                QQC2.Label { required property string modelData; textFormat: Text.PlainText; text: modelData; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
            }
        }
    }
}
