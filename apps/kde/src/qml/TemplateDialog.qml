import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Save as template": what would be saved, to look at first.
SyDialog {
    id: dialog
    objectName: "templateDialog"
    property string key: ""
    title: "Save as template"
    preferredWidth: Look.size(680)
    function propose(values) {
        const before = key
        key = app.templates.add(values)
        if (before !== "") app.templates.revert(before)
        open()
    }
    // Closed without saving: nothing of it stays.
    onClosed: { if (key !== "") app.templates.revert(key); key = "" }
    Connections {
        target: app.templates
        function onSaved(saved) { if (saved === dialog.key) { dialog.key = ""; dialog.close() } }
    }

    ColumnLayout {
        TemplateEditor { Layout.fillWidth: true; key: dialog.key }
    }
    footer: DialogButtons {
        objectName: "templateDialogButtons"
        acceptText: "Save"
        error: app.plainText(app.templates.problem)
        onRejected: dialog.close()
        onAccepted: app.templates.save(dialog.key)
    }
}
