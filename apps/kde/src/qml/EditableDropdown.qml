import QtQuick
import QtQuick.Templates as T

/// A Dropdown that also takes what is typed.
Dropdown {
    id: c
    editable: true
    contentItem: T.TextField {
        leftPadding: 12; rightPadding: 32
        text: c.editText
        font.pixelSize: Look.size(13)
        font.family: "monospace"
        color: Look.ink
        verticalAlignment: TextInput.AlignVCenter
        selectionColor: Brand.signalOrange
        selectedTextColor: Brand.carbon
        selectByMouse: true
        clip: true
        autoScroll: activeFocus
    }
    background: Rectangle { radius: Look.radius; color: Look.card; border.width: c.activeFocus ? 2 : 1; border.color: c.activeFocus ? Look.focus : Look.edge }
}
