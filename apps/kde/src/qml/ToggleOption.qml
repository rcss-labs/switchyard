import QtQuick

/// A Toggle with its words beside it; a click on either turns it.
Toggle {
    id: option
    implicitHeight: Math.max(Look.control, words.implicitHeight + Look.s)
    implicitWidth: 40 + Look.s + Math.ceil(words.implicitWidth)
    indicator.y: (height - 22) / 2
    Accessible.name: text
    Words { id: words; x: 40 + Look.s; width: option.width - x; anchors.verticalCenter: parent.verticalCenter; text: option.text; wrapMode: Text.Wrap }
}
