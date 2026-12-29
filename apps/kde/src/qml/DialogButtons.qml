import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

/// The buttons of a dialog, at the bottom right, with why the action was refused above them.
T.Control {
    id: row
    property string acceptText: "OK"
    property string cancelText: "Cancel"
    property string acceptName: objectName + "Accept"
    property string cancelName: objectName + "Cancel"
    property bool acceptEnabled: true
    property bool cancelEnabled: true
    property bool destructive: false
    /// False where Return must not do it although it is not drawn as destructive.
    property bool enterSubmits: true
    property bool busy: false
    property string error: ""
    property string errorName: objectName + "Error"
    /// At the left of the row, and between Cancel and the action.
    property alias leading: before.data
    default property alias extra: between.data
    /// The margin around, set by the dialog when this is its footer.
    property int frame: 0
    /// Set by the dialog for its footer, whose keys do not pass through its content.
    property var keys: null
    Keys.onPressed: (event) => { if (keys) keys(event) }
    signal accepted()
    signal rejected()

    function focusCancel() { cancel.forceActiveFocus(Qt.TabFocusReason) }
    /// What Return in a field of the dialog does.
    function submit() { if (accept.visible && accept.enabled && !accept.noEnter) accepted() }

    Layout.fillWidth: true
    leftPadding: frame
    rightPadding: frame
    bottomPadding: frame
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding

    contentItem: ColumnLayout {
        spacing: Look.m
        Kirigami.InlineMessage {
            objectName: row.errorName
            Layout.fillWidth: true
            visible: text !== ""
            type: Kirigami.MessageType.Error
            text: row.error
        }
        RowLayout {
            spacing: Look.s
            RowLayout { id: before; Layout.fillWidth: false; spacing: Look.s }
            Item { Layout.fillWidth: true }
            ActionButton { id: cancel; readonly property bool noEnter: row.destructive; objectName: row.cancelName; text: row.cancelText; visible: text !== ""; enabled: row.cancelEnabled; onClicked: row.rejected() }
            RowLayout { id: between; Layout.fillWidth: false; visible: children.length > 0; spacing: Look.s }
            ActionButton {
                id: accept
                readonly property bool noEnter: row.destructive || !row.enterSubmits
                objectName: row.acceptName
                visible: row.acceptText !== ""
                kind: row.destructive ? "danger" : "primary"
                text: row.busy ? "Working..." : row.acceptText
                enabled: row.acceptEnabled && !row.busy
                onClicked: row.accepted()
                // Qt presses a button with the Select key too.
                Keys.onSelectPressed: (event) => event.accepted = noEnter
            }
        }
    }
}
