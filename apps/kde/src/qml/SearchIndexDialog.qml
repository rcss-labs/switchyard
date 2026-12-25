import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// "Delete the index": it is built again from the conversations, which are not changed.
SyDialog {
    id: dialog
    title: "Delete the search index?"
    ColumnLayout {
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "It is built again from the conversations on this computer, which are not changed. Until then, search finds less."
        }
    }
    footer: DialogButtons {
        objectName: "indexButtons"
        acceptText: "Delete and build again"
        destructive: true
        onRejected: dialog.close()
        onAccepted: { dialog.close(); app.search.rebuild() }
    }
}
