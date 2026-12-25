import QtQuick
import QtQuick.Templates as T

/// Several lines of text to type. It scrolls inside its own frame.
T.ScrollView {
    id: view
    property alias text: area.text
    property alias placeholderText: area.placeholderText
    property alias readOnly: area.readOnly
    property alias area: area
    property bool mono: false
    /// A key on its way into the text: a form that sends on Return accepts it here.
    signal keyPressed(var event)
    implicitHeight: Look.size(96)
    implicitWidth: 260
    padding: 2
    T.ScrollBar.vertical: ThinBar { parent: view; x: view.width - width - 2; y: 2; height: view.height - 4 }
    background: Rectangle {
        radius: Look.radius
        color: Look.card
        border.width: area.activeFocus ? 2 : 1
        border.color: area.activeFocus ? Look.focus : Look.edge
    }
    T.TextArea {
        id: area
        leftPadding: 10; rightPadding: 14; topPadding: 8; bottomPadding: 8
        wrapMode: TextEdit.Wrap
        selectByMouse: true
        font.pixelSize: view.mono ? Look.size(13) : Look.text
        font.family: view.mono ? "monospace" : Application.font.family
        color: Look.ink
        placeholderTextColor: Look.quiet
        selectionColor: Brand.signalOrange
        selectedTextColor: Brand.carbon
        // Tab leaves the field: a form is filled in from the keyboard.
        Keys.onPressed: (event) => view.keyPressed(event)
        Keys.onTabPressed: nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
        Keys.onBacktabPressed: nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
        Text {
            visible: area.text === "" && area.preeditText === ""
            x: area.leftPadding; y: area.topPadding
            width: area.width - x - area.rightPadding
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: area.placeholderText
            font: area.font
            color: Look.quiet
        }
    }
}
