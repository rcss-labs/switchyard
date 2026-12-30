import QtQuick
import QtQuick.Layouts

/// The questions about a server: accepting a changed key, and removing it.
Item {
    id: questions
    property var ctl: app.servers
    /// The start of the dialogs' object names.
    property string prefix: "server"
    /// What the question to remove a server says after its name.
    property var gone: (server) => server.hasSecret ? " Its password is deleted." : ""
    function askRemove(row) { removal.ask(row) }
    function askChange(row, fingerprint) { change.ask(row, fingerprint) }
    function closeAll() { removal.close(); change.close() }

    // Both keys as they were when it was asked; Core refuses when the server shows yet another one by now.
    SyDialog {
        id: change
        objectName: questions.prefix + "KeyChange"
        property var server: ({})
        property string fingerprint: ""
        function ask(row, offered) { server = row; fingerprint = offered; open() }
        preferredWidth: Look.size(520)
        title: (server.accept || "Accept the new key") + "?"
        component Print: ColumnLayout {
            id: print_
            property string label
            property alias value: digits.text
            property alias valueName: digits.objectName
            Layout.fillWidth: true
            spacing: 0
            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; small: true; quiet: true; text: print_.label }
            TextEdit {
                id: digits
                Layout.fillWidth: true
                readOnly: true
                selectByMouse: true
                activeFocusOnTab: true
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAnywhere
                color: Look.ink
                selectionColor: Brand.signalOrange
                selectedTextColor: Brand.carbon
                font.family: "monospace"
                font.pixelSize: Look.size(13)
                font.underline: activeFocus
                Accessible.name: print_.label + ": " + text
            }
        }
        Words {
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            color: Look.toneInk("bad")
            text: (change.server.name || "") + " no longer shows what you accepted. That is so after it was set up anew, and also when another machine answers in its place."
        }
        Print { label: "Accepted before \u00b7 " + (change.server.acceptedType || ""); value: change.server.accepted || ""; valueName: "serverKeyOld" }
        Print { label: "Shown now \u00b7 " + (change.server.offeredType || ""); value: change.fingerprint; valueName: "serverKeyNew" }
        footer: DialogButtons {
            objectName: "serverKeyButtons"
            acceptText: change.server.accept || "Accept the new key"
            destructive: true
            onRejected: change.close()
            onAccepted: {
                questions.ctl.acceptKey(change.server.id, change.fingerprint)
                change.close()
            }
        }
    }

    SyDialog {
        id: removal
        objectName: questions.prefix + "Remove"
        property var server: ({})
        function ask(row) { server = row; open() }
        preferredWidth: Look.size(440)
        title: server.protocol === "postgres" || server.protocol === "mongodb" ? "Remove database" : "Remove server"
        Words {
            objectName: "serverRemoveText"
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            text: "Remove " + (removal.server.name || "") + "?" + questions.gone(removal.server)
        }
        footer: DialogButtons {
            objectName: "serverRemoveButtons"
            acceptText: "Remove"
            destructive: true
            onRejected: removal.close()
            onAccepted: {
                questions.ctl.remove(removal.server.id)
                removal.close()
            }
        }
    }
}
