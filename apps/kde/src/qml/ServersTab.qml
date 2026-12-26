import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// The servers this agent may reach by name (docs/api.md, "Servers"; app.servers). Read while the panel is open. The
/// words of each row are made in C++; what a server printed is never shown here.
Item {
    id: tab
    objectName: "serversTab"
    property var agent: ({})
    readonly property var view: app.servers.revision >= 0 ? app.servers.view : ({})
    /// A finished agent keeps its list, without buttons.
    readonly property bool finished: agent.state === "done"

    readonly property bool looking: app.panel === "servers" && app.windowShown
    property string shownFor: ""
    function watch() {
        if (agent.id) app.servers.showFor(agent.id, looking)
    }
    onLookingChanged: watch()
    onAgentChanged: {
        // A form or a question was about the agent that was on screen.
        if (shownFor !== "" && shownFor !== (agent.id || "")) { form.close(); databaseForm.close(); removal.close(); change.close() }
        shownFor = agent.id || ""
        watch()
    }
    Component.onCompleted: { shownFor = agent.id || ""; watch() }
    Component.onDestruction: if (shownFor !== "") app.servers.showFor(shownFor, false)

    // What gets the keyboard is brought into sight.
    readonly property Item keyboardAt: Window.activeFocusItem
    onKeyboardAtChanged: {
        const flick = scroll.contentItem
        let inside = keyboardAt
        while (inside && inside !== body) inside = inside.parent
        if (!inside) return
        const top = keyboardAt.mapToItem(flick.contentItem, 0, 0).y
        if (top - Look.m < flick.contentY) flick.contentY = Math.max(0, top - Look.m)
        else if (top + keyboardAt.height + Look.m > flick.contentY + flick.height) flick.contentY = top + keyboardAt.height + Look.m - flick.height
    }

    component Line: Words { Layout.fillWidth: true; wrapMode: Text.Wrap }

    QQC2.ScrollView {
        id: scroll
        anchors.fill: parent
        QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
        ColumnLayout {
            width: scroll.availableWidth
            spacing: 0
            ColumnLayout {
                id: body
                Layout.fillWidth: true
                Layout.margins: Look.l
                spacing: Look.m

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Look.m
                    Line { objectName: "serversReach"; visible: !tab.finished; quiet: true; text: "This agent reaches them by name: yard connect NAME" + (tab.view.hasDatabase ? ", or yard query NAME for a database" : "") }
                    ActionButton {
                        objectName: "serverAdd"
                        visible: !tab.finished && tab.view.loaded === true
                        Layout.alignment: Qt.AlignTop
                        text: "Add server"
                        icon.name: "list-add"
                        onClicked: form.add()
                    }
                    ActionButton {
                        objectName: "databaseAdd"
                        visible: !tab.finished && tab.view.loaded === true && (tab.view.databaseProtocols || []).length > 0
                        Layout.alignment: Qt.AlignTop
                        text: "Add database"
                        icon.name: "list-add"
                        onClicked: databaseForm.add()
                    }
                }
                Rectangle {
                    visible: (tab.view.note || "") !== ""
                    Layout.fillWidth: true
                    implicitHeight: note.implicitHeight + Look.m * 2
                    radius: Look.radius
                    color: Qt.tint(Look.page, Look.toneWash("attention"))
                    Words {
                        id: note
                        objectName: "serversNote"
                        x: Look.m
                        y: Look.m
                        width: parent.width - Look.m * 2
                        wrapMode: Text.Wrap
                        text: tab.view.note || ""
                    }
                }
                // A Runner too old for servers: what the owner runs, as on the Hosts screen.
                ColumnLayout {
                    visible: (tab.view.updateCommand || "") !== ""
                    Layout.fillWidth: true
                    spacing: Look.xs
                    Line { quiet: true; text: "Run this on this computer:" }
                    TextEdit {
                        objectName: "serversUpdateCommand"
                        Layout.fillWidth: true
                        readOnly: true
                        selectByMouse: true
                        activeFocusOnTab: true
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        text: tab.view.updateCommand || ""
                        color: Look.ink
                        selectionColor: Brand.signalOrange
                        selectedTextColor: Brand.carbon
                        font.family: "monospace"
                        font.pixelSize: Look.size(13)
                        font.underline: activeFocus
                        Accessible.name: "Command that updates Switchyard there: " + text
                    }
                }
                Line { objectName: "serversError"; visible: text !== ""; color: Look.toneInk("bad"); text: tab.view.error || "" }
                Line { visible: tab.view.loaded !== true && (tab.view.error || "") === ""; quiet: true; text: "Reading\u2026" }
                EmptyNote {
                    objectName: "serversEmpty"
                    visible: tab.view.loaded === true && app.servers.rows.count === 0
                    Layout.fillWidth: true
                    Layout.topMargin: Look.xl
                    iconName: "network-server"
                    title: "No servers"
                    text: tab.finished ? "This agent was given none." : "Add a server, and this agent reaches it by its name, without seeing the password."
                }
                Repeater {
                    model: app.servers.rows
                    ServerRow {
                        Layout.fillWidth: true
                        finished: tab.finished
                        usable: tab.view.usable === true
                        hasRdpProgram: tab.view.hasRdpProgram === true
                        onEditAsked: row.isDatabase ? databaseForm.edit(row) : form.edit(row)
                        onRemoveAsked: removal.ask(row)
                        onChangeAsked: (fingerprint) => change.ask(row, fingerprint)
                    }
                }
            }
        }
    }

    ServerForm {
        id: form
        view: tab.view
        onHost: !!tab.agent.host && tab.agent.host !== "local"
    }

    DatabaseForm {
        id: databaseForm
        view: tab.view
    }

    // Both keys as they were when it was asked; Core refuses when the server shows yet another one by now.
    SyDialog {
        id: change
        objectName: "serverKeyChange"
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
                app.servers.acceptKey(change.server.id, change.fingerprint)
                change.close()
            }
        }
    }

    SyDialog {
        id: removal
        objectName: "serverRemove"
        property var server: ({})
        function ask(row) { server = row; open() }
        preferredWidth: Look.size(440)
        title: server.protocol === "postgres" || server.protocol === "mongodb" ? "Remove database" : "Remove server"
        Words {
            objectName: "serverRemoveText"
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            text: "Remove " + (removal.server.name || "") + "?" + (removal.server.hasSecret ? " Its password is deleted." : "")
        }
        footer: DialogButtons {
            objectName: "serverRemoveButtons"
            acceptText: "Remove"
            destructive: true
            onRejected: removal.close()
            onAccepted: {
                app.servers.remove(removal.server.id)
                removal.close()
            }
        }
    }
}
