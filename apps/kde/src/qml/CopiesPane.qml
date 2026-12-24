import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings, Disk: the old copies of the code. The one screen from which the owner deletes folders: a kept row says
/// why, and nothing goes without the confirmation that shows every path (CopiesConfirmDialog). Names and paths come
/// from outside: every one is plain text.
ColumnLayout {
    id: pane
    objectName: "copiesPane"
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
    spacing: Kirigami.Units.largeSpacing
    // The list is read, and measured by Core, only while it can be seen.
    onVisibleChanged: app.copies.setShown(visible)
    Component.onCompleted: if (visible) app.copies.setShown(true)

    function toggleNames(id) {
        const next = Object.assign({}, expanded)
        next[id] = !next[id]
        expanded = next
    }

    CopiesConfirmDialog {}

    Panel {
        title: "Old copies of the code"
        Layout.fillWidth: true
        Layout.maximumWidth: Kirigami.Units.gridUnit * 56

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                Kirigami.Heading { objectName: "copiesTotal"; level: 3; textFormat: Text.PlainText; text: pane.v.total || ""; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap }
                QQC2.Label { textFormat: Text.PlainText; text: pane.v.merged || ""; visible: !!pane.v.loaded; opacity: 0.75; Layout.fillWidth: true; wrapMode: Text.Wrap }
            }
            QQC2.BusyIndicator { visible: !!pane.v.measuring; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
            QQC2.Label { textFormat: Text.PlainText; text: pane.v.measuring ? "Measuring\u2026" : pane.v.measured || ""; visible: text !== ""; opacity: 0.6; font: Kirigami.Theme.smallFont }
            QQC2.Button {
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
            QQC2.Label { objectName: "copiesResult"; textFormat: Text.PlainText; text: pane.v.result || ""; Layout.fillWidth: true; wrapMode: Text.Wrap; font.bold: true }
            QQC2.Button { objectName: "copiesResultDone"; text: "OK"; onClicked: app.copies.dismissResult() }
        }
        Repeater {
            model: pane.v.notListed || []
            QQC2.Label { required property var modelData; textFormat: Text.PlainText; text: modelData; opacity: 0.7; Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
        RowLayout {
            visible: !pane.v.loaded && !!pane.v.loading
            QQC2.BusyIndicator { running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
            QQC2.Label { textFormat: Text.PlainText; text: "Looking at the copies\u2026"; opacity: 0.7 }
        }
        QQC2.Label { textFormat: Text.PlainText; visible: !!pane.v.loaded && pane.rows.length === 0; text: "There is no old copy of the code."; opacity: 0.7 }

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
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Separator { Layout.fillWidth: true }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        opacity: line.copy.removable || line.copy.state ? 1 : 0.6
                        QQC2.Label {
                            textFormat: Text.PlainText
                            text: line.copy.label || ""
                            font.bold: true
                            font.underline: !!line.copy.sessionId && open.hovered
                            Layout.fillWidth: true
                            elide: Text.ElideMiddle
                            HoverHandler { id: open; cursorShape: line.copy.sessionId ? Qt.PointingHandCursor : Qt.ArrowCursor }
                            TapHandler { enabled: !!line.copy.sessionId; onTapped: app.selectAgent(line.copy.sessionId) }
                        }
                        QQC2.Label { textFormat: Text.PlainText; text: line.copy.summary || ""; font: Kirigami.Theme.smallFont; Layout.fillWidth: true; wrapMode: Text.WrapAtWordBoundaryOrAnywhere }
                        Repeater {
                            model: pane.expanded[line.copy.id] ? line.copy.names : []
                            QQC2.Label { required property var modelData; textFormat: Text.PlainText; text: modelData; font.family: "monospace"; Layout.fillWidth: true; wrapMode: Text.WrapAnywhere }
                        }
                        QQC2.Label {
                            objectName: "copyState_" + (line.copy.id || "")
                            textFormat: Text.PlainText
                            visible: !!line.copy.state
                            text: line.copy.stateText || ""
                            color: line.copy.state === "kept" || line.copy.state === "unknown" ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.textColor
                            font.bold: true
                            Layout.fillWidth: true
                            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        }
                    }
                    QQC2.Button {
                        flat: true
                        visible: (line.copy.names || []).length > 0
                        text: pane.expanded[line.copy.id] ? "Hide" : "Show"
                        onClicked: pane.toggleNames(line.copy.id)
                    }
                    QQC2.Label {
                        textFormat: Text.PlainText
                        text: line.copy.size || ""
                        opacity: line.copy.measured ? 1 : 0.6
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 8
                    }
                    QQC2.ToolButton {
                        id: more
                        objectName: "copyMenu_" + (line.copy.id || "")
                        icon.name: "overflow-menu"
                        display: QQC2.AbstractButton.IconOnly
                        text: "Actions"
                        Accessible.name: "Actions for " + (line.copy.label || "")
                        onClicked: menu.openFor(line.copy, more)
                    }
                }
            }
        }
        QQC2.Button {
            objectName: "copiesMore"
            visible: !pane.showAll && pane.rows.length > 3
            text: "Show " + (pane.rows.length - 3) + " more"
            onClicked: pane.showAll = true
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            QQC2.ProgressBar { visible: !!pane.job.running; from: 0; to: Math.max(1, pane.job.total || 1); value: pane.job.done || 0 }
            QQC2.Label { textFormat: Text.PlainText; visible: !!pane.job.running; text: (pane.job.done || 0) + " of " + (pane.job.total || 0) }
            QQC2.Label {
                textFormat: Text.PlainText
                visible: !pane.job.running
                text: "Kept: everything with work that exists only here"
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                Layout.fillWidth: true
                wrapMode: Text.Wrap
            }
            Item { Layout.fillWidth: true; visible: !!pane.job.running }
            QQC2.BusyIndicator { visible: !!pane.v.sending; running: visible; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
            QQC2.Button {
                objectName: "copiesStop"
                visible: !!pane.job.running
                text: pane.job.stopping ? "Stopping after this copy\u2026" : "Stop"
                enabled: !pane.job.stopping && pane.connected
                onClicked: app.copies.stop()
            }
            PrimaryButton {
                objectName: "copiesFree"
                visible: !pane.job.running && !!pane.v.button
                enabled: !pane.v.busy && pane.connected
                text: (pane.v.button || "") + "\u2026"
                onClicked: app.copies.askFree()
            }
        }
    }

    Panel {
        title: "Removed in the last 7 days"
        visible: pane.removed.length > 0
        Layout.fillWidth: true
        Layout.maximumWidth: Kirigami.Units.gridUnit * 56
        Repeater {
            model: app.copies.removedIds
            RowLayout {
                id: gone
                required property string copyId
                readonly property var entry: pane.removedById[copyId] || ({})
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    QQC2.Label { textFormat: Text.PlainText; text: gone.entry.label || ""; font.bold: true; Layout.fillWidth: true; elide: Text.ElideMiddle }
                    QQC2.Label { textFormat: Text.PlainText; text: gone.entry.when || ""; font: Kirigami.Theme.smallFont; opacity: 0.7 }
                    QQC2.Label { textFormat: Text.PlainText; visible: !!gone.entry.problem; text: gone.entry.problem || ""; color: Kirigami.Theme.negativeTextColor; Layout.fillWidth: true; wrapMode: Text.Wrap }
                }
                QQC2.Label {
                    objectName: "removedUnknown_" + (gone.entry.id || "")
                    textFormat: Text.PlainText
                    visible: !!gone.entry.notKnown
                    text: "Not known yet whether it was removed"
                    color: Kirigami.Theme.neutralTextColor
                    font.bold: true
                }
                QQC2.Button {
                    objectName: "copyBringBack_" + (gone.entry.id || "")
                    visible: !gone.entry.notKnown
                    text: gone.entry.restoring ? "Bringing back\u2026" : "Bring back"
                    enabled: !gone.entry.restoring && !pane.job.running && pane.connected
                    onClicked: app.copies.restore(gone.entry.id)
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
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                font.bold: true
                objectName: "buildQuestionText"
                text: "Count \u201c" + app.copies.shown(buildQuestion.name) + "\u201d as build output in " + app.copies.shown(buildQuestion.project.split("/").pop()) + "?"
            }
            QQC2.Label {
                textFormat: Text.PlainText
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
