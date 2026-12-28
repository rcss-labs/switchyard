import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// "Terminals": shells without an AI, directly below the agents. They are no agents: Core does not know them.
ColumnLayout {
    id: section
    objectName: "terminalList"
    signal openRequested(string id)
    signal newRequested()
    signal renameRequested(string id)
    signal closeRequested(string id)
    signal inFolderRequested()
    spacing: 2

    Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
    // One row also when there is none: a low window keeps its room for what is below.
    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: 10
        spacing: Look.s
        Words { small: true; font.weight: Font.DemiBold; color: Look.quiet; text: "Terminals" }
        Words {
            objectName: "noTerminals"
            visible: app.shells.rows.length === 0
            Layout.fillWidth: true
            elide: Text.ElideRight
            quiet: true
            small: true
            text: "No terminals yet."
        }
        Item { visible: app.shells.rows.length > 0; Layout.fillWidth: true }
        ActionButton {
            objectName: "newTerminalButton"
            kind: "ghost"
            implicitHeight: Look.size(20)
            implicitWidth: implicitHeight
            icon.name: "list-add"
            // Without Core a terminal would open out of sight (MainView shows the page that says Core is away).
            enabled: app.connectionState === "connected"
            tip: "New terminal"
            onClicked: section.newRequested()
        }
        ActionButton {
            objectName: "newTerminalMenuButton"
            kind: "ghost"
            implicitHeight: Look.size(20)
            implicitWidth: implicitHeight
            icon.name: "arrow-down"
            enabled: app.connectionState === "connected"
            tip: "More"
            Accessible.name: "More ways to open a terminal"
            onClicked: menu.popup(this, 0, height)
        }
    }
    QQC2.Menu {
        id: menu
        QQC2.MenuItem { objectName: "newTerminalInFolder"; text: "New terminal in folder\u2026"; icon.name: "folder-open"; onTriggered: section.inFolderRequested() }
    }

    ListView {
        id: rows
        objectName: "terminalRows"
        Layout.fillWidth: true
        // A few rows in view; more of them scroll.
        Layout.preferredHeight: Math.min(contentHeight, Look.size(132))
        visible: count > 0
        clip: true
        interactive: contentHeight > height
        spacing: 2
        boundsBehavior: Flickable.StopAtBounds
        model: app.shells.rows
        QQC2.ScrollBar.vertical: ThinBar {}
        // The row on screen stays in view when the list changes or another row is opened.
        function reveal() {
            const index = app.shells.rows.findIndex(r => r.id === app.shells.selected)
            if (index >= 0) positionViewAtIndex(index, ListView.Contain)
        }
        Connections { target: app.shells; function onSelectedChanged() { Qt.callLater(rows.reveal) } function onChanged() { Qt.callLater(rows.reveal) } }

        delegate: T.ItemDelegate {
            id: row
            required property var modelData
            readonly property string shellId: modelData.id
            width: ListView.view.width
            implicitHeight: Look.size(32)
            objectName: "terminalRow_" + modelData.name
            hoverEnabled: true
            highlighted: app.shells.selected === shellId
            onClicked: { forceActiveFocus(); section.openRequested(shellId) }
            Accessible.role: Accessible.Button
            Accessible.name: modelData.name + (modelData.missing ? ", its folder is gone" : "")
            TapHandler { acceptedButtons: Qt.RightButton; onTapped: rowMenu.popup() }
            background: Rectangle {
                radius: 8
                color: row.highlighted ? Look.pick : row.hovered ? Look.hover : "transparent"
                border.width: row.visualFocus ? 2 : 0
                border.color: Look.focus
            }
            contentItem: RowLayout {
                spacing: Look.s
                Item { implicitWidth: 6 }
                // A shell runs in it now.
                Rectangle { implicitWidth: 8; implicitHeight: 8; radius: 4; color: row.modelData.open ? Look.toneInk("good") : "transparent"; border.width: 1; border.color: row.modelData.open ? "transparent" : Look.edge }
                Words { Layout.fillWidth: true; elide: Text.ElideRight; text: row.modelData.name }
                Words { visible: row.modelData.missing; small: true; quiet: true; text: "Folder is gone" }
                ActionButton {
                    objectName: "closeTerminal_" + row.modelData.name
                    visible: row.hovered || row.highlighted
                    kind: "ghost"
                    implicitHeight: Look.size(24)
                    implicitWidth: implicitHeight
                    icon.name: "dialog-close"
                    tip: "Close"
                    onClicked: section.closeRequested(row.shellId)
                }
            }
            QQC2.Menu {
                id: rowMenu
                QQC2.MenuItem { objectName: "renameTerminal"; text: "Rename\u2026"; icon.name: "edit-rename"; onTriggered: section.renameRequested(row.shellId) }
                QQC2.MenuItem { objectName: "closeTerminalMenu"; text: "Close"; icon.name: "dialog-close"; onTriggered: section.closeRequested(row.shellId) }
            }
        }
    }
}
