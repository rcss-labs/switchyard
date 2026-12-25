import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T

/// One answer to choose, with what it means under it.
T.Button {
    id: c
    property string title
    property string note
    implicitHeight: Math.max(Look.size(62), words.implicitHeight + 24); hoverEnabled: true
    Accessible.name: title
    contentItem: Item { ColumnLayout {
        id: words
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.l; rightMargin: Look.l }
        spacing: 3
        Words { wrapMode: Text.Wrap; text: c.title; font.weight: Font.DemiBold; Layout.fillWidth: true }
        Words { visible: c.note !== ""; wrapMode: Text.Wrap; text: c.note; quiet: true; font.pixelSize: Look.size(13); Layout.fillWidth: true }
    } }
    background: Rectangle { radius: 8; color: c.down ? Look.pick : Look.card; border.width: c.hovered || c.visualFocus ? 2 : 1; border.color: c.visualFocus ? Look.focus : c.hovered ? Brand.signalOrange : Look.edge }
}
