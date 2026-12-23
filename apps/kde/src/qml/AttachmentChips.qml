import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The files a form sends with the first message (app.attachments): a chip each, a paper-clip, drop and paste.
ColumnLayout {
    id: box
    /// Made when the form is; null until then.
    property var files: null
    readonly property var chips: files ? files.files : []
    Component.onCompleted: files = app.attachments.createSet()
    /// For the fields of the form: a paste of a picture or files becomes a chip, a paste of text stays the field's.
    function paste(event) {
        if (app.attachments.supported && event.matches(StandardKey.Paste) && files.takeClipboard()) event.accepted = true
    }
    objectName: "attachmentChips"
    visible: app.attachments.supported
    spacing: Kirigami.Units.smallSpacing
    activeFocusOnTab: true
    Keys.onPressed: (event) => paste(event)

    Flow {
        Layout.fillWidth: true
        Layout.preferredWidth: Kirigami.Units.gridUnit * 20
        visible: box.chips.length > 0
        spacing: Kirigami.Units.smallSpacing
        Repeater {
            model: box.chips.length
            Rectangle {
                id: chip
                required property int index
                readonly property var file: box.chips[index] || ({})
                objectName: "chip_" + index
                width: Math.min(row.implicitWidth + Kirigami.Units.largeSpacing, box.width)
                height: row.implicitHeight + Kirigami.Units.smallSpacing
                radius: Kirigami.Units.cornerRadius
                color: Qt.alpha(file.problem ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor, 0.08)
                RowLayout {
                    id: row
                    anchors { fill: parent; leftMargin: Kirigami.Units.largeSpacing }
                    spacing: Kirigami.Units.smallSpacing
                    QQC2.Label { objectName: "chipName_" + chip.index; textFormat: Text.PlainText; text: chip.file.name || ""; elide: Text.ElideMiddle; Layout.fillWidth: true }
                    QQC2.Label {
                        objectName: "chipInfo_" + chip.index
                        textFormat: Text.PlainText
                        text: chip.file.problem || chip.file.info || ""
                        color: chip.file.problem ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                        opacity: chip.file.problem ? 1 : 0.65
                        font: Kirigami.Theme.smallFont
                    }
                    QQC2.ToolButton {
                        objectName: "chipRemove_" + chip.index
                        icon.name: "edit-delete-remove"
                        display: QQC2.AbstractButton.IconOnly
                        text: "Remove " + (chip.file.name || "")
                        onClicked: box.files.remove(chip.index)
                    }
                }
            }
        }
    }
    RowLayout {
        spacing: Kirigami.Units.smallSpacing
        QQC2.ToolButton {
            objectName: "attachButton"
            icon.name: "mail-attachment"
            text: "Attach\u2026"
            onClicked: picker.open()
        }
        QQC2.Label { text: "Drop files here or paste with Ctrl+V"; font: Kirigami.Theme.smallFont; opacity: 0.65 }
    }
    FileDialog { id: picker; title: "Attach files"; fileMode: FileDialog.OpenFiles; onAccepted: box.files.addUrls(selectedFiles) }
}
