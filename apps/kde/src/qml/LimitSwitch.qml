import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// A switch of the limits: it shows what is stored, and a click saves its own key only.
QQC2.CheckBox {
    id: box
    required property string key
    Layout.fillWidth: true
    function stored() { return app.limits.revision >= 0 && app.limits.switchOn(box.key) }
    checked: stored()
    enabled: app.connectionState === "connected"
    onClicked: {
        app.limits.setSwitch(box.key, checked)
        checked = Qt.binding(stored)
    }
}
