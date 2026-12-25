import QtQuick
import QtQuick.Controls as QQC2

/// A link to a page on the web, opened by whoever handles `clicked`.
QQC2.AbstractButton {
    id: link
    activeFocusOnTab: true
    Accessible.role: Accessible.Link
    Accessible.name: text
    contentItem: Words {
        text: "\u2197 " + link.text
        font.underline: link.hovered || link.visualFocus
        color: Look.toneInk("attention")
    }
    HoverHandler { cursorShape: Qt.PointingHandCursor }
}
