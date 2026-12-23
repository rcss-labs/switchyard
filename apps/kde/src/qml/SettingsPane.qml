import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Common frame of a settings section: title, a save row with its result message.
ColumnLayout {
    id: pane
    property string title
    property bool showSave: true
    property string saveText: "Save"
    property alias saveName: saveButton.objectName
    property bool saving: false
    property string message: ""
    property bool failed: false
    default property alias content: body.data
    signal saveRequested()

    /// What `collect` read from the fields when they were last filled.
    property var shownAs: null
    /// Fills the fields from the settings with `fill`; what the owner changed and has not saved stays.
    function keepingEdits(fill, collect) {
        const mine = shownAs ? collect() : null
        fill(app.settings)
        const stored = collect()
        if (mine) fill(app.rebasedSettings(mine, shownAs, stored))
        shownAs = stored
    }

    function report(ok, text) { saving = false; failed = !ok; message = text }
    function saveSettings(patch, done) {
        saving = true
        message = ""
        app.saveSettings(patch, function(ok, m) {
            report(ok, ok ? "Saved" : m)
            if (done) done(ok)
        })
    }

    spacing: Kirigami.Units.largeSpacing
    Kirigami.Heading { textFormat: Text.PlainText; level: 2; text: pane.title }

    ColumnLayout { id: body; Layout.fillWidth: true; spacing: Kirigami.Units.largeSpacing }
    RowLayout {
        visible: pane.showSave
        PrimaryButton { id: saveButton; text: pane.saving ? "Saving..." : pane.saveText; enabled: !pane.saving; onClicked: pane.saveRequested() }
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: pane.message
            color: pane.failed ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.positiveTextColor
        }
    }
}
