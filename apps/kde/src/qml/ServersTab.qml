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
        if (shownFor !== "" && shownFor !== (agent.id || "")) { form.close(); removal.close() }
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
                    Line { quiet: true; text: "This agent reaches them by name: yard connect NAME" }
                    ActionButton {
                        objectName: "serverAdd"
                        visible: !tab.finished && tab.view.loaded === true
                        Layout.alignment: Qt.AlignTop
                        text: "Add server"
                        icon.name: "list-add"
                        onClicked: form.add()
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
                        onEditAsked: form.edit(row)
                        onRemoveAsked: removal.ask(row)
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

    SyDialog {
        id: removal
        objectName: "serverRemove"
        property var server: ({})
        function ask(row) { server = row; open() }
        preferredWidth: Look.size(440)
        title: "Remove server"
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
