import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Common frame of a settings section: title, admin lock banner, a save row with its result message.
ColumnLayout {
    id: pane
    property string title
    property bool admin: false
    property bool showSave: true
    property string saveText: "Save"
    property bool saving: false
    property string message: ""
    property bool failed: false
    default property alias content: body.data
    signal saveRequested()

    function report(ok, text) { saving = false; failed = !ok; message = text }
    function saveSettings(patch, done) {
        saving = true
        message = ""
        app.call("settings.save", { settings: Object.assign({}, app.settings, patch) }, function(ok, r, m) {
            report(ok, ok ? "Saved" : m)
            if (done) done(ok)
        })
    }

    spacing: Kirigami.Units.largeSpacing
    Kirigami.Heading { textFormat: Text.PlainText; level: 2; text: pane.title }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: pane.admin
        type: app.adminUnlocked ? Kirigami.MessageType.Positive : Kirigami.MessageType.Information
        text: app.plainText(app.adminUnlocked ? "Admin settings are unlocked for a few minutes." : "These are admin settings. Changing them asks you to unlock with KWallet.")
        actions: Kirigami.Action {
            visible: !app.adminUnlocked
            text: "Unlock now"
            icon.name: "object-unlocked"
            onTriggered: app.unlockAdmin(function(ok, r, m) { if (!ok) pane.report(false, m) })
        }
    }
    ColumnLayout { id: body; Layout.fillWidth: true; spacing: Kirigami.Units.largeSpacing }
    RowLayout {
        visible: pane.showSave
        PrimaryButton { text: pane.saving ? "Saving..." : pane.saveText; enabled: !pane.saving; onClicked: pane.saveRequested() }
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: pane.message
            color: pane.failed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor
        }
    }
}
