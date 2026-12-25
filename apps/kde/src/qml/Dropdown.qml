import QtQuick
import QtQuick.Templates as T

/// A choice from a list. With objects as the model, `textRole` names what is shown.
T.ComboBox {
    id: c
    implicitHeight: Look.control; implicitWidth: 190
    hoverEnabled: true
    contentItem: Words { leftPadding: 12; rightPadding: 32; text: c.displayText; verticalAlignment: Text.AlignVCenter }
    indicator: Glyph { source: "arrow-down"; size: 14; x: c.width - 25; y: (c.height - 14) / 2 }
    background: Rectangle { radius: Look.radius; color: c.hovered ? Look.hover : Look.card; border.width: c.visualFocus ? 2 : 1; border.color: c.visualFocus ? Look.focus : Look.edge }
    delegate: T.ItemDelegate {
        id: d
        required property var modelData
        required property int index
        width: ListView.view.width; height: Look.control; hoverEnabled: true
        highlighted: c.highlightedIndex === index
        contentItem: Words { leftPadding: 10; text: c.textRole ? d.modelData[c.textRole] : d.modelData; verticalAlignment: Text.AlignVCenter; font.weight: c.currentIndex === d.index ? Font.DemiBold : Font.Normal }
        background: Rectangle { radius: Look.radius; color: d.highlighted || d.hovered ? Look.hover : "transparent" }
    }
    popup: T.Popup {
        y: c.height + 4; width: c.width; padding: 5; implicitHeight: contentItem.implicitHeight + 10
        contentItem: ListView { implicitHeight: Math.min(contentHeight, Look.control * 9); T.ScrollBar.vertical: ThinBar {} model: c.delegateModel; currentIndex: c.highlightedIndex; clip: true }
        background: Rectangle { radius: 8; color: Look.card; border.color: Look.edge }
    }
}
