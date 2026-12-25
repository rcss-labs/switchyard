import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts

/// The log bundles of an agent: what was unpacked, what was left out and why (app.bundles).
ColumnLayout {
    id: tab
    objectName: "bundlesTab"
    property var agent: ({})
    spacing: Look.s
    readonly property var view: app.bundles.revision >= 0 ? app.bundles.view : ({})

    readonly property bool looking: app.panel === "bundles" && app.windowShown
    function watch() { if (agent.id) app.bundles.showFor(agent.id, looking) }
    onLookingChanged: watch()
    onAgentChanged: { shownFor = agent.id || ""; watch() }
    property string shownFor: ""
    Component.onCompleted: { shownFor = agent.id || ""; watch() }
    Component.onDestruction: if (shownFor !== "") app.bundles.showFor(shownFor, false)

    component Quiet: PlainLine { Layout.fillWidth: true; color: Look.quiet; font.pixelSize: Look.small }
    component Line: PlainLine { Layout.fillWidth: true; color: Look.ink }
    Flow {
        Layout.fillWidth: true
        Layout.margins: Look.l
        Layout.topMargin: Look.m
        Layout.bottomMargin: 0
        spacing: Look.s
        ActionButton { objectName: "bundleChoose"; text: "Give a bundle\u2026"; icon.name: "list-add"; onClicked: picker.open() }
        Words { height: Look.control; verticalAlignment: Text.AlignVCenter; small: true; quiet: true; text: "or drop an archive or a log on the terminal" }
    }
    FileDialog { id: picker; title: "Give a bundle"; onAccepted: app.bundles.add(tab.agent.id, app.localPath(selectedFile)) }
    // A file that is already on the agent's computer is unpacked there.
    RowLayout {
        visible: !!tab.view.host
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        spacing: Look.s
        EntryField { id: hostPath; objectName: "bundleHostPath"; Layout.fillWidth: true; implicitWidth: 100; mono: true; placeholderText: "Path on " + (tab.view.host || ""); Accessible.name: placeholderText }
        ActionButton {
            objectName: "bundleHostGive"
            text: "Give"
            enabled: hostPath.text.trim() !== ""
            onClicked: { app.bundles.add(tab.agent.id, hostPath.text.trim(), true); hostPath.clear() }
        }
    }
    PlainLine { objectName: "bundleProblem"; Layout.fillWidth: true; Layout.leftMargin: Look.l; Layout.rightMargin: Look.l; color: Look.toneInk("bad"); text: tab.view.problem || "" }
    ListView {
        id: list
        objectName: "bundlesList"
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        spacing: Look.m
        topMargin: Look.xs
        bottomMargin: Look.l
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
                spacing: Look.xs
                Words { text: lines.title; font.weight: Font.DemiBold }
                Repeater {
                    model: lines.texts
                    RowLayout {
                        id: one
                        required property string modelData
                        required property int index
                        Layout.fillWidth: true
                        Line { text: one.modelData }
                        ActionButton {
                            kind: "ghost"
                            objectName: lines.readName + (one.index ? "_" + one.index : "")
                            visible: app.logReader.supported && !!lines.reads[one.index]
                            text: "Read"
                            Accessible.name: "Read " + one.modelData + " in the log reader"
                            onClicked: app.readFile(tab.agent.id, lines.reads[one.index])
                        }
                    }
                }
            }
            Rectangle {
                id: card
                objectName: "bundle_" + delegate.copyId
                x: Look.l
                width: parent.width - Look.l * 2
                implicitHeight: facts.implicitHeight + Look.m * 2
                radius: Look.cardRadius
                color: Look.card
                border.color: Look.line
                ColumnLayout {
                    id: facts
                    x: Look.m
                    y: Look.m
                    width: parent.width - Look.m * 2
                    spacing: Look.s
                    RowLayout {
                        spacing: Look.s
                        Words { text: delegate.row.name || ""; font.weight: Font.DemiBold; Layout.fillWidth: true }
                        Words { text: delegate.row.stateText || ""; quiet: true }
                    }
                    Quiet { font.family: "monospace"; text: delegate.row.path || "" }
                    Line { objectName: "bundleReason_" + delegate.copyId; text: delegate.row.reason || "" }
                    Line { text: delegate.row.progress || "" }
                    QQC2.ProgressBar { visible: delegate.row.canCancel === true; Layout.fillWidth: true; indeterminate: !(delegate.row.fraction >= 0); value: Math.max(0, delegate.row.fraction || 0) }
                    Line { text: delegate.row.summary || "" }
                    Line { text: delegate.row.span || "" }
                    Line { color: Look.toneInk("attention"); text: delegate.row.stopped || "" }
                    Lines { title: "Left out"; texts: delegate.row.leftOut || [] }
                    Lines { title: "Errors and warnings"; texts: delegate.row.errors || []; reads: delegate.row.errorReads || []; readName: "bundleRead_" + delegate.copyId }
                    Line { text: delegate.row.noErrors || "" }
                    Quiet { text: delegate.row.counted || "" }
                    Lines { title: "Folders"; texts: delegate.row.folders || [] }
                    Lines { title: "Largest files"; texts: delegate.row.largest || []; reads: delegate.row.largestReads || []; readName: "bundleReadLarge_" + delegate.copyId }
                    Repeater {
                        model: delegate.row.notes || []
                        Quiet { required property string modelData; text: modelData }
                    }
                    Flow {
                        Layout.fillWidth: true
                        spacing: Look.s
                        ActionButton { objectName: "bundleTell_" + delegate.copyId; visible: delegate.row.canTell === true; text: "Tell the agent"; onClicked: app.bundles.tell(delegate.copyId) }
                        ActionButton { objectName: "bundleCopy_" + delegate.copyId; visible: delegate.row.canTell === true; text: "Copy path"; icon.name: "edit-copy"; onClicked: app.bundles.copyPath(delegate.copyId) }
                        ActionButton { objectName: "bundleCancel_" + delegate.copyId; visible: delegate.row.canCancel === true; text: "Cancel"; onClicked: app.bundles.cancel(delegate.copyId) }
                        ActionButton { objectName: "bundleRemove_" + delegate.copyId; kind: "danger"; visible: delegate.row.canRemove === true; text: "Remove"; icon.name: "edit-delete"; onClicked: app.bundles.remove(delegate.copyId) }
                    }
                }
            }
        }
    }
}
