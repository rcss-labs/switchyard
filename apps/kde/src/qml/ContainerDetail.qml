import QtQuick
import QtQuick.Layouts

/// The chosen container, and why Switchyard says it belongs to an agent. Every text in it came from Docker, an image or a
/// Compose file, so it is shown as plain text.
Panel {
    id: detail
    property var machine
    readonly property var info: machine ? machine.containerDetail : ({})
    title: info.name || ""
    trailing: RowLayout {
        spacing: Look.s
        Swatch { mark: detail.info.mark || ""; round: true }
        Words { text: detail.info.healthLabel || "" }
    }
    RowLayout {
        Layout.fillWidth: true
        visible: (detail.info.agentId || "") !== ""
        spacing: Look.m
        Glyph { source: "utilities-terminal-symbolic"; size: 16 }
        Words { objectName: "containerAgent"; text: detail.info.agentName || ""; font.weight: Font.DemiBold; wrapMode: Text.Wrap; Layout.fillWidth: true }
        ActionButton { objectName: "showAgent"; text: "Show Agent"; onClicked: detail.machine.select(detail.info.agentId) }
    }
    Words { objectName: "containerWhy"; text: detail.info.why || ""; wrapMode: Text.Wrap; Layout.fillWidth: true; quiet: true }
    Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
    Repeater { model: detail.info.facts || []; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
    Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
    Repeater {
        model: detail.info.details || []
        ColumnLayout {
            required property var modelData
            Layout.fillWidth: true
            spacing: Look.xs
            Words { text: modelData.name; small: true; quiet: true }
            Repeater {
                model: modelData.values
                Words { required property string modelData; text: modelData; wrapMode: Text.WrapAnywhere; Layout.fillWidth: true }
            }
        }
    }
}
