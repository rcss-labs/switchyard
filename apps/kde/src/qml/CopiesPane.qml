import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings, Disk: the old copies of the code. The one screen from which the owner deletes folders: a kept row says
/// why, and nothing goes without the confirmation that shows every path (CopiesConfirmDialog). Names and paths come
/// from outside: every one is plain text.
SettingsPane {
    id: pane
    objectName: "copiesPane"
    title: "Disk"
    property bool showAll: false
    property var expanded: ({}) // ids whose file names are shown
    readonly property var v: app.copies.view
    readonly property var rows: v.rows || []
    readonly property var removed: v.removed || []
    // By id: the lists keep their rows while copies come and go.
    readonly property var rowsById: byId(rows)
    readonly property var removedById: byId(removed)
    function byId(list) {
        const found = {}
        for (const one of list) found[one.id] = one
        return found
    }
    readonly property var job: v.job || ({})
    readonly property bool connected: app.connectionState === "connected"
    // The list is read, and measured by Core, only while it can be seen.
    onVisibleChanged: app.copies.setShown(visible)
    Component.onCompleted: if (visible) app.copies.setShown(true)

    function toggleNames(id) {
        const next = Object.assign({}, expanded)
        next[id] = !next[id]
        expanded = next
    }

    CopiesConfirmDialog {}

    Card {
        title: "Old copies of the code"
      ColumnLayout {
        Layout.fillWidth: true
        Layout.margins: Look.l
        spacing: Look.s

        RowLayout {
            Layout.fillWidth: true
            spacing: Look.l
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                Words { objectName: "copiesTotal"; font.pixelSize: Look.size(17); font.weight: Font.DemiBold; text: pane.v.total || ""; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap }
                Words { text: pane.v.merged || ""; visible: !!pane.v.loaded; quiet: true; Layout.fillWidth: true; wrapMode: Text.Wrap }
            }
            QQC2.BusyIndicator { visible: !!pane.v.measuring; running: visible; implicitWidth: Look.size(22); implicitHeight: implicitWidth }
            Words { text: pane.v.measuring ? "Measuring\u2026" : pane.v.measured || ""; visible: text !== ""; quiet: true; small: true }
            ActionButton {
                objectName: "copiesMeasure"
                text: "Measure again"
                visible: !pane.v.measuring
                enabled: pane.connected && !pane.v.busy && !pane.v.loading
                onClicked: app.copies.load(true)
            }
        }
        Kirigami.InlineMessage { Layout.fillWidth: true; visible: text !== ""; type: Kirigami.MessageType.Warning; text: app.plainText(pane.v.notice || "") }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: text !== ""
            type: Kirigami.MessageType.Error
            text: app.plainText(pane.v.error || "")
            actions: [Kirigami.Action { text: "Try again"; onTriggered: app.copies.load() }]
        }
        RowLayout {
            visible: !!pane.v.result
            Layout.fillWidth: true
            Words { objectName: "copiesResult"; text: pane.v.result || ""; Layout.fillWidth: true; wrapMode: Text.Wrap; font.weight: Font.DemiBold }
            ActionButton { objectName: "copiesResultDone"; text: "OK"; onClicked: app.copies.dismissResult() }
        }
        Repeater {
            model: pane.v.notListed || []
            Words { required property var modelData; text: modelData; quiet: true; Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
        RowLayout {
            visible: !pane.v.loaded && !!pane.v.loading
            QQC2.BusyIndicator { running: visible; implicitWidth: Look.size(22); implicitHeight: implicitWidth }
            Words { text: "Looking at the copies\u2026"; quiet: true }
        }
        Words { visible: !!pane.v.loaded && pane.rows.length === 0; text: "There is no old copy of the code."; quiet: true }

        Repeater {
            model: app.copies.rowIds
            ColumnLayout {
                id: line
                required property int index
                required property string copyId
                readonly property var copy: pane.rowsById[copyId] || ({})
                objectName: "copyRow_" + (copy.id || "")
                // The first three, the rest on request, and whatever something is happening to.
                visible: pane.showAll || index < 3 || !!copy.state
                Layout.fillWidth: true
                spacing: Look.s
                Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Look.l
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        opacity: line.copy.removable || line.copy.state ? 1 : 0.6
                        Words {
                                        text: line.copy.label || ""
                            font.weight: Font.DemiBold
                            font.underline: !!line.copy.sessionId && open.hovered
                            Layout.fillWidth: true
                            elide: Text.ElideMiddle
                            HoverHandler { id: open; cursorShape: line.copy.sessionId ? Qt.PointingHandCursor : Qt.ArrowCursor }
                            TapHandler { enabled: !!line.copy.sessionId; onTapped: app.selectAgent(line.copy.sessionId) }
                        }
                        Words { text: line.copy.summary || ""; small: true; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere }
                        Repeater {
                            model: pane.expanded[line.copy.id] ? line.copy.names : []
                            Words { required property var modelData; text: modelData; font.family: "monospace"; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                        }
                        Words {
                            objectName: "copyState_" + (line.copy.id || "")
                                        visible: !!line.copy.state
                            text: line.copy.stateText || ""
                            color: line.copy.state === "kept" || line.copy.state === "unknown" ? Look.toneInk("attention") : Look.ink
                            font.weight: Font.DemiBold
                            Layout.fillWidth: true
                            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        }
                    }
                    ActionButton {
                        kind: "ghost"
                        visible: (line.copy.names || []).length > 0
                        text: pane.expanded[line.copy.id] ? "Hide" : "Show"
                        onClicked: pane.toggleNames(line.copy.id)
                    }
                    Words {
                                text: line.copy.size || ""
                        opacity: line.copy.measured ? 1 : 0.6
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Look.size(120)
                    }
                    ActionButton {
                        id: more
                        objectName: "copyMenu_" + (line.copy.id || "")
                        kind: "ghost"
                        icon.name: "overflow-menu"
                        tip: "Actions"
                        Accessible.name: "Actions for " + (line.copy.label || "")
                        onClicked: menu.openFor(line.copy, more)
                    }
                }
            }
        }
        ActionButton {
            objectName: "copiesMore"
            visible: !pane.showAll && pane.rows.length > 3
            text: "Show " + (pane.rows.length - 3) + " more"
            onClicked: pane.showAll = true
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
        Words {
            visible: !pane.job.running
            text: "Kept: everything with work that exists only here"
            small: true
            quiet: true
            Layout.fillWidth: true
            wrapMode: Text.Wrap
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Look.l
            QQC2.ProgressBar { visible: !!pane.job.running; from: 0; to: Math.max(1, pane.job.total || 1); value: pane.job.done || 0 }
            Words { visible: !!pane.job.running; text: (pane.job.done || 0) + " of " + (pane.job.total || 0) }
            Item { Layout.fillWidth: true }
            QQC2.BusyIndicator { visible: !!pane.v.sending; running: visible; implicitWidth: Look.size(22); implicitHeight: implicitWidth }
            ActionButton {
                objectName: "copiesStop"
                visible: !!pane.job.running
                text: pane.job.stopping ? "Stopping after this copy\u2026" : "Stop"
                enabled: !pane.job.stopping && pane.connected
                onClicked: app.copies.stop()
            }
            ActionButton {
                kind: "primary"
                objectName: "copiesFree"
                visible: !pane.job.running && !!pane.v.button
                enabled: !pane.v.busy && pane.connected
                text: (pane.v.button || "") + "\u2026"
                onClicked: app.copies.askFree()
            }
        }
      }
    }

    Card {
        title: "Removed in the last 7 days"
        visible: pane.removed.length > 0
      ColumnLayout {
        Layout.fillWidth: true
        Layout.margins: Look.l
        spacing: Look.m
        Repeater {
            model: app.copies.removedIds
            RowLayout {
                id: gone
                required property string copyId
                readonly property var entry: pane.removedById[copyId] || ({})
                Layout.fillWidth: true
                spacing: Look.l
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Words { text: gone.entry.label || ""; font.weight: Font.DemiBold; Layout.fillWidth: true; elide: Text.ElideMiddle }
                    Words { text: gone.entry.when || ""; small: true; quiet: true }
                    Words { visible: !!gone.entry.problem; text: gone.entry.problem || ""; color: Look.toneInk("bad"); Layout.fillWidth: true; wrapMode: Text.Wrap }
                }
                Words {
                    objectName: "removedUnknown_" + (gone.entry.id || "")
                        visible: !!gone.entry.notKnown
                    text: "Not known yet whether it was removed"
                    color: Look.toneInk("attention")
                    font.weight: Font.DemiBold
                }
                ActionButton {
                    objectName: "copyBringBack_" + (gone.entry.id || "")
                    visible: !gone.entry.notKnown
                    text: gone.entry.restoring ? "Bringing back\u2026" : "Bring back"
                    enabled: !gone.entry.restoring && !pane.job.running && pane.connected
                    onClicked: app.copies.restore(gone.entry.id)
                }
            }
        }
      }
    }

    // One menu, holding the copy it was opened for: rows move while sizes arrive.
    QQC2.Menu {
        id: menu
        property var copy: ({})
        function openFor(copy, button) {
            menu.copy = copy
            popup(button, 0, button.height)
        }
        QQC2.MenuItem {
            objectName: "copyFreeOne"
            text: "Free this copy\u2026"
            visible: !!menu.copy.canFree
            height: visible ? implicitHeight : 0
            enabled: !pane.v.busy && pane.connected
            onTriggered: app.copies.askFree(menu.copy.id)
        }
        QQC2.MenuItem {
            text: "Open agent"
            visible: !!menu.copy.sessionId
            height: visible ? implicitHeight : 0
            onTriggered: app.selectAgent(menu.copy.sessionId)
        }
        Repeater {
            model: menu.copy.buildNames || []
            QQC2.MenuItem {
                required property var modelData
                required property int index
                objectName: "copyBuild_" + index
                text: "Count \u201c" + app.plainText(app.copies.shown(modelData)).replace(/&/g, "&&") + "\u201d as build output here\u2026"
                enabled: !pane.v.busy && pane.connected
                onTriggered: buildQuestion.ask(modelData, menu.copy.project)
            }
        }
        QQC2.MenuItem { text: "Copy path"; onTriggered: app.copies.copyPath(menu.copy.id) }
    }

    SyDialog {
        id: buildQuestion
        property string name
        property string project
        function ask(name, project) {
            buildQuestion.name = name
            buildQuestion.project = project
            open()
        }
        title: "Count as build output"
        onOpened: buildButtons.focusCancel()
        ColumnLayout {
            spacing: Look.l
            Words {
                Layout.fillWidth: true
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                font.weight: Font.DemiBold
                objectName: "buildQuestionText"
                text: "Count \u201c" + app.copies.shown(buildQuestion.name) + "\u201d as build output in " + app.copies.shown(buildQuestion.project.split("/").pop()) + "?"
            }
            Words {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Every ignored file or folder of this name, in every copy of this project, no longer keeps a copy. It is deleted with a freed copy and cannot be brought back."
            }
            DialogButtons {
                id: buildButtons
                objectName: "buildButtons"
                acceptText: "Count as build output"
                destructive: true
                onRejected: buildQuestion.close()
                onAccepted: { app.copies.countAsBuild(buildQuestion.name, buildQuestion.project); buildQuestion.close() }
            }
        }
    }
}
