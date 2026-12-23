import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// Cancel + primary action footer shared by the dialogs.
RowLayout {
    id: row
    property string acceptText: "OK"
    property bool acceptEnabled: true
    property bool destructive: false
    property bool busy: false
    signal accepted()
    signal rejected()
    Layout.fillWidth: true
    Item { Layout.fillWidth: true }
    function focusCancel() { cancel.forceActiveFocus() }
    QQC2.Button { id: cancel; objectName: row.objectName + "Cancel"; text: "Cancel"; onClicked: row.rejected() }
    PrimaryButton {
        objectName: row.objectName + "Accept"
        text: row.busy ? "Working..." : row.acceptText
        enabled: row.acceptEnabled && !row.busy
        fill: row.destructive ? "#DA4453" : Brand.signalOrange
        onClicked: row.accepted()
    }
}
