import QtQuick
import QtQuick.Templates as T

/// A choice of a few, all in sight. `options` is [{ id, label }], `current` the chosen id; the owner of the value sets
/// `current` after `picked`. Each option is found as `prefix` + id.
Rectangle {
    id: seg
    property var options: []
    property string current: ""
    property string prefix: "segment-"
    signal picked(string id)
    implicitHeight: Look.control
    implicitWidth: row.implicitWidth + 6
    radius: Look.radius + 1
    color: Look.hover
    Row {
        id: row
        x: 3; y: 3
        spacing: 2
        Repeater {
            model: seg.options
            T.AbstractButton {
                id: option
                required property var modelData
                objectName: seg.prefix + modelData.id
                text: modelData.label
                checkable: true
                autoExclusive: true
                checked: seg.current === modelData.id
                height: seg.height - 6
                implicitWidth: label.implicitWidth + Look.size(26)
                hoverEnabled: true
                onClicked: seg.picked(modelData.id)
                Accessible.role: Accessible.RadioButton
                Accessible.name: text
                contentItem: Item { Words { id: label; anchors.centerIn: parent; text: option.text; quiet: !option.checked; font.weight: Font.Medium } }
                background: Rectangle {
                    radius: 5
                    color: option.checked ? (Look.dark ? "#4A4945" : "#FFFFFF") : "transparent"
                    border.width: option.visualFocus ? 2 : 0
                    border.color: Look.focus
                }
            }
        }
    }
}
