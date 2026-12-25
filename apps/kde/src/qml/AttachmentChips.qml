import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts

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
    spacing: Look.s
    Keys.onPressed: (event) => paste(event)

    Flow {
        Layout.fillWidth: true
        Layout.preferredWidth: Look.size(360)
        visible: box.chips.length > 0
        spacing: Look.s
        Repeater {
            model: box.chips.length
            Rectangle {
                id: chip
                required property int index
                readonly property var file: box.chips[index] || ({})
                objectName: "chip_" + index
                width: Math.min(row.implicitWidth + Look.xs, box.width)
                height: row.implicitHeight + Look.xs
                radius: Look.radius
                color: file.problem ? Look.toneWash("bad") : Look.hover
                RowLayout {
                    id: row
                    anchors { fill: parent; leftMargin: Look.m }
                    spacing: Look.s
                    Words { objectName: "chipName_" + chip.index; text: chip.file.name || ""; elide: Text.ElideMiddle; Layout.fillWidth: true }
                    Words {
                        objectName: "chipInfo_" + chip.index
                        text: chip.file.problem || chip.file.info || ""
                        color: chip.file.problem ? Look.toneInk("bad") : Look.quiet
                        small: true
                    }
                    ActionButton {
                        objectName: "chipRemove_" + chip.index
                        kind: "ghost"
                        icon.name: "edit-delete-remove"
                        tip: "Remove " + (chip.file.name || "")
                        onClicked: box.files.remove(chip.index)
                    }
                }
            }
        }
    }
    RowLayout {
        spacing: Look.m
        ActionButton {
            kind: "ghost"
            objectName: "attachButton"
            icon.name: "mail-attachment"
            text: "Attach\u2026"
            onClicked: picker.open()
        }
        Words { text: "Drop files here or paste with Ctrl+V"; small: true; quiet: true; Layout.fillWidth: true }
    }
    FileDialog { id: picker; title: "Attach files"; fileMode: FileDialog.OpenFiles; onAccepted: box.files.addUrls(selectedFiles) }
}
