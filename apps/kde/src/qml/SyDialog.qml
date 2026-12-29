import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

/// Every dialog: a title with a close button, what it holds, which scrolls when the window is too low for it, and the
/// buttons at the bottom right, 24 from the edges. It also tells the app it is open, so the terminal widget (which sits
/// above the QML scene) can hide.
T.Dialog {
    id: dialog
    default property alias content: body.data
    property int preferredWidth: Look.size(600)
    /// The height of the whole dialog; less than 0: as high as its content.
    property int preferredHeight: -1
    /// The area that scrolls, for an owner that brings a line of it into view.
    readonly property alias flickable: flick
    /// A failure no page shows by itself, heard while this dialog is open: the bar that says it is behind the dimming.
    property string notice: ""
    /// False while the owner must not leave it: Escape and the close button are off.
    property bool closable: true

    parent: T.Overlay.overlay
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.round((parent.height - height) / 2) : 0
    width: Math.min(preferredWidth, parent ? parent.width - Look.xl * 2 : preferredWidth)
    height: Math.min(preferredHeight >= 0 ? preferredHeight
                     : implicitContentHeight + topPadding + bottomPadding + implicitHeaderHeight + implicitFooterHeight,
                     parent ? parent.height - Look.xl * 2 : 100000)
    modal: true
    focus: true
    // A click beside the dialog would throw away what was typed; Escape and the close button say it on purpose.
    closePolicy: closable ? T.Popup.CloseOnEscape : T.Popup.NoAutoClose
    // The focus ring of a field at the edge is drawn outside it: the scrolled area is wider than the text by 4.
    leftPadding: Look.xl - Look.xs
    rightPadding: Look.xl - Look.xs
    bottomPadding: footer && footer.visible ? Look.l - Look.xs : Look.xl - Look.xs

    background: Rectangle { color: Look.page; radius: Look.cardRadius; border.color: Look.line }
    T.Overlay.modal: Rectangle { color: Qt.rgba(0, 0, 0, Look.dark ? 0.6 : 0.4) }
    enter: Transition { NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 100 } }
    exit: Transition { NumberAnimation { property: "opacity"; from: 1; to: 0; duration: 80 } }

    header: Item {
        implicitHeight: heading.implicitHeight + Look.xl + Look.l - Look.xs
        Keys.onPressed: (event) => dialog.enterKey(event)
        RowLayout {
            id: heading
            anchors { left: parent.left; right: parent.right; top: parent.top; leftMargin: Look.xl; rightMargin: Look.l; topMargin: Look.l }
            spacing: Look.m
            Words {
                objectName: "dialogTitle"
                Layout.fillWidth: true
                Layout.topMargin: Look.s
                wrapMode: Text.Wrap
                text: dialog.title
                font.pixelSize: Look.size(20)
                font.weight: Font.DemiBold
            }
            ActionButton {
                objectName: "dialogClose"
                Layout.alignment: Qt.AlignTop
                kind: "ghost"
                icon.name: "window-close"
                tip: "Close"
                enabled: dialog.closable
                onClicked: dialog.reject()
            }
        }
    }
    // For a dialog that only names its standard buttons.
    footer: DialogButtons {
        visible: dialog.standardButtons !== T.Dialog.NoButton
        acceptText: "OK"
        onAccepted: dialog.accept()
        onRejected: dialog.reject()
    }

    contentItem: FocusScope {
        implicitHeight: column.implicitHeight
        implicitWidth: 0
        Keys.onPressed: (event) => dialog.enterKey(event)
        ColumnLayout {
            id: column
            anchors.fill: parent
            spacing: Look.s
            Kirigami.InlineMessage {
                objectName: "dialogNotice"
                Layout.fillWidth: true
                Layout.leftMargin: Look.xs
                Layout.rightMargin: Look.xs
                visible: dialog.notice !== ""
                type: Kirigami.MessageType.Error
                text: dialog.notice
            }
            Flickable {
                id: flick
                Layout.fillWidth: true
                Layout.fillHeight: true
                implicitHeight: body.implicitHeight + Look.xs * 2
                contentWidth: width
                contentHeight: body.implicitHeight + Look.xs * 2
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                // In the margin, so that it covers no field.
                T.ScrollBar.vertical: ThinBar { parent: dialog.contentItem; x: flick.x + flick.width + 2; y: flick.y; height: flick.height }
                ColumnLayout {
                    id: body
                    x: Look.xs
                    y: Look.xs
                    width: flick.width - Look.xs * 2
                    spacing: Look.l
                }
            }
        }
        // Tab may take the focus to a field that is scrolled away.
        readonly property Item focused: Window.activeFocusItem
        onFocusedChanged: {
            let up = focused
            while (up && up !== body) {
                if (up.scrollsItself === true) return // a long text scrolls itself: bringing its top into view would jump
                up = up.parent
            }
            if (!up) return
            const top = focused.mapToItem(flick.contentItem, 0, 0).y - Look.xs
            const bottom = top + focused.height + Look.xs * 2
            if (top < flick.contentY) flick.contentY = Math.max(0, top)
            else if (bottom > flick.contentY + flick.height) flick.contentY = Math.min(bottom - flick.height, top)
        }
    }

    // ---- buttons and keys

    /// The row of buttons: the footer, or one the content holds.
    function buttonRow() {
        if (footer && footer.visible && footer.submit) return footer
        const find = (item) => {
            for (const child of item.children) {
                if (child.submit && child.visible) return child
                const found = find(child)
                if (found) return found
            }
            return null
        }
        return find(body)
    }
    /// Return submits, except where it cannot be taken back; on a button it presses that button.
    function enterKey(event) {
        if (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter) return
        if (event.modifiers & ~(Qt.ControlModifier | Qt.KeypadModifier)) return
        event.accepted = true
        if (event.isAutoRepeat || !opened) return
        const at = contentItem.Window.activeFocusItem
        if (at && at.clicked && at.down !== undefined && !at.checkable) {
            if (at.enabled && !at.noEnter) at.clicked()
            return
        }
        const row = buttonRow()
        if (row) row.submit()
    }
    /// The first field, else the first control; beside a button that cannot be taken back, on Cancel.
    function focusFirst() {
        const row = buttonRow()
        if (row && row.destructive) { row.focusCancel(); return }
        let control = null
        const find = (item) => {
            for (const child of item.children) {
                if (!child.visible || !child.enabled) continue
                if (child.cursorPosition !== undefined && child.readOnly === false) return child
                if (!control && child.activeFocusOnTab) control = child
                const found = find(child)
                if (found) return found
            }
            return null
        }
        const first = find(body) || control || contentItem
        first.forceActiveFocus(Qt.TabFocusReason)
    }

    // A footer put in by a dialog gets the margins of the frame.
    function frameFooter() {
        if (!footer || footer.frame === undefined) return
        footer.frame = Look.xl
        footer.keys = dialog.enterKey
    }
    onFooterChanged: frameFooter()
    Component.onCompleted: {
        frameFooter()
        for (const child of body.children) child.Layout.fillWidth = true
    }

    // ---- the terminal

    property bool counted: false
    function uncount() {
        if (!counted) return
        counted = false
        Brand.overlayCount = Math.max(0, Brand.overlayCount - 1)
    }
    onAboutToShow: { notice = ""; flick.contentY = 0 }
    onOpened: {
        if (!counted) { counted = true; Brand.overlayCount++ }
        focusFirst()
    }
    onClosed: uncount()
    // A dialog that goes while open (with the panel that holds it) says so too.
    Component.onDestruction: uncount()

    property Connections failures: Connections {
        target: typeof app !== "undefined" ? app : null
        enabled: dialog.opened
        ignoreUnknownSignals: true
        function onErrorMessage(text) { if (!Brand.saidByThePage(text)) dialog.notice = app.plainText(text) }
    }
}
