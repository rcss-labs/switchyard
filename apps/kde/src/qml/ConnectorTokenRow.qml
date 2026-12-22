import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Write-only token entry for one connector. The token is typed into a masked field, sent once through
/// connectors.set_token and cleared. It is never read back, shown, logged or kept in a property.
RowLayout {
    id: row
    property string connector
    property string label
    readonly property var info: {
        for (const c of app.connectors) if (c.name === connector) return c
        return null
    }
    property string message: ""
    property bool failed: false
    property bool busy: false
    Layout.fillWidth: true
    spacing: Kirigami.Units.largeSpacing

    QQC2.Label { textFormat: Text.PlainText; text: row.label; Layout.preferredWidth: Kirigami.Units.gridUnit * 9; elide: Text.ElideRight }
    QQC2.Label {
        textFormat: Text.PlainText
        text: row.info ? (row.info.configured ? "Token set" : "No token") : "Unknown"
        color: row.info && row.info.configured ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.disabledTextColor
        Layout.preferredWidth: Kirigami.Units.gridUnit * 5
    }
    QQC2.TextField {
        id: field
        Layout.fillWidth: true
        echoMode: TextInput.Password
        passwordMaskDelay: 0
        inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
        placeholderText: "Paste a new token"
        enabled: !row.busy
        Accessible.name: row.label + " token"
        Accessible.passwordEdit: true
    }
    QQC2.Button {
        text: row.busy ? "Saving..." : "Save token"
        enabled: field.text.length > 0 && !row.busy
        onClicked: {
            row.busy = true
            const token = field.text
            field.text = ""
            app.call("connectors.set_token", { name: row.connector, token: token }, function(ok, r, m) {
                row.busy = false
                row.failed = !ok
                row.message = ok ? "Saved" : m
            })
        }
    }
    QQC2.Label { textFormat: Text.PlainText; text: row.message; color: row.failed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor; Layout.maximumWidth: Kirigami.Units.gridUnit * 10; elide: Text.ElideRight }
}
