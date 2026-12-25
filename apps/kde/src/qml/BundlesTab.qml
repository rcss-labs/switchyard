import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The log bundles of an agent: what was unpacked, what was left out and why (app.bundles).
ColumnLayout {
    id: tab
    objectName: "bundlesTab"
    property var agent: ({})
    spacing: Kirigami.Units.smallSpacing
    readonly property var view: app.bundles.revision >= 0 ? app.bundles.view : ({})

    readonly property bool looking: app.panel === "bundles" && app.windowShown
    function watch() { if (agent.id) app.bundles.showFor(agent.id, looking) }
    onLookingChanged: watch()
    onAgentChanged: { shownFor = agent.id || ""; watch() }
    property string shownFor: ""
    Component.onCompleted: { shownFor = agent.id || ""; watch() }
    Component.onDestruction: if (shownFor !== "") app.bundles.showFor(shownFor, false)

    RowLayout {
        Layout.margins: Kirigami.Units.smallSpacing
        QQC2.Button { objectName: "bundleChoose"; text: "Give a bundle\u2026"; icon.name: "list-add"; onClicked: picker.open() }
        PlainLine { Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: "or drop an archive or a log on the terminal" }
    }
    FileDialog { id: picker; title: "Give a bundle"; onAccepted: app.bundles.add(tab.agent.id, app.localPath(selectedFile)) }
    // A file that is already on the agent's computer is unpacked there.
    RowLayout {
        visible: !!tab.view.host
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        QQC2.TextField { id: hostPath; objectName: "bundleHostPath"; Layout.fillWidth: true; placeholderText: "Path on " + (tab.view.host || "") }
        QQC2.Button {
            objectName: "bundleHostGive"
            text: "Give"
            enabled: hostPath.text.trim() !== ""
            onClicked: { app.bundles.add(tab.agent.id, hostPath.text.trim(), true); hostPath.clear() }
        }
    }
    PlainLine { objectName: "bundleProblem"; Layout.fillWidth: true; Layout.leftMargin: Kirigami.Units.largeSpacing; color: Kirigami.Theme.negativeTextColor; text: tab.view.problem || "" }
    ListView {
        id: list
        objectName: "bundlesList"
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        spacing: Kirigami.Units.largeSpacing
        model: app.bundles.rowIds
        QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
        delegate: Item {
            id: delegate
            required property string copyId
            readonly property var row: app.bundles.revision >= 0 ? app.bundles.item(copyId) : ({})
            width: list.width
            implicitHeight: card.implicitHeight
            component Lines: ColumnLayout {
                id: lines
                property string title
                property var texts: []
                /// Beside a text file: its path, for "Read".
                property var reads: []
                property string readName
                visible: texts.length > 0
                Layout.fillWidth: true
                spacing: 0
                QQC2.Label { text: lines.title; font.bold: true }
                Repeater {
                    model: lines.texts
                    RowLayout {
                        id: one
                        required property string modelData
                        required property int index
                        Layout.fillWidth: true
                        PlainLine { Layout.fillWidth: true; text: one.modelData }
                        QQC2.ToolButton {
                            objectName: lines.readName + (one.index ? "_" + one.index : "")
                            visible: app.logReader.supported && !!lines.reads[one.index]
                            text: "Read"
                            Accessible.name: "Read " + one.modelData + " in the log reader"
                            onClicked: app.readFile(tab.agent.id, lines.reads[one.index])
                        }
                    }
                }
            }
            Panel {
                id: card
                objectName: "bundle_" + delegate.copyId
                x: Kirigami.Units.smallSpacing
                width: parent.width - 2 * x - Kirigami.Units.largeSpacing // clear of the scroll bar
                title: delegate.row.name || ""
                trailing: QQC2.Label { textFormat: Text.PlainText; text: delegate.row.stateText || ""; opacity: 0.7 }
                PlainLine { Layout.fillWidth: true; font.family: "monospace"; opacity: 0.7; text: delegate.row.path || "" }
                PlainLine { objectName: "bundleReason_" + delegate.copyId; Layout.fillWidth: true; text: delegate.row.reason || "" }
                PlainLine { Layout.fillWidth: true; text: delegate.row.progress || "" }
                QQC2.ProgressBar { visible: delegate.row.canCancel === true; Layout.fillWidth: true; indeterminate: !(delegate.row.fraction >= 0); value: Math.max(0, delegate.row.fraction || 0) }
                PlainLine { Layout.fillWidth: true; text: delegate.row.summary || "" }
                PlainLine { Layout.fillWidth: true; text: delegate.row.span || "" }
                PlainLine { Layout.fillWidth: true; color: Kirigami.Theme.neutralTextColor; text: delegate.row.stopped || "" }
                Lines { title: "Left out"; texts: delegate.row.leftOut || [] }
                Lines { title: "Errors and warnings"; texts: delegate.row.errors || []; reads: delegate.row.errorReads || []; readName: "bundleRead_" + delegate.copyId }
                PlainLine { Layout.fillWidth: true; text: delegate.row.noErrors || "" }
                PlainLine { Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: delegate.row.counted || "" }
                Lines { title: "Folders"; texts: delegate.row.folders || [] }
                Lines { title: "Largest files"; texts: delegate.row.largest || []; reads: delegate.row.largestReads || []; readName: "bundleReadLarge_" + delegate.copyId }
                Repeater {
                    model: delegate.row.notes || []
                    PlainLine { required property string modelData; Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: modelData }
                }
                RowLayout {
                    QQC2.Button { objectName: "bundleTell_" + delegate.copyId; visible: delegate.row.canTell === true; text: "Tell the agent"; onClicked: app.bundles.tell(delegate.copyId) }
                    QQC2.Button { objectName: "bundleCopy_" + delegate.copyId; visible: delegate.row.canTell === true; text: "Copy path"; icon.name: "edit-copy"; onClicked: app.bundles.copyPath(delegate.copyId) }
                    QQC2.Button { objectName: "bundleCancel_" + delegate.copyId; visible: delegate.row.canCancel === true; text: "Cancel"; onClicked: app.bundles.cancel(delegate.copyId) }
                    QQC2.Button { objectName: "bundleRemove_" + delegate.copyId; visible: delegate.row.canRemove === true; text: "Remove"; icon.name: "edit-delete"; onClicked: app.bundles.remove(delegate.copyId) }
                }
            }
        }
    }
}
