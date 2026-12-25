import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Switchyard.Native

Item {
    id: tab
    property var agent: ({})
    property bool active: true
    RemoteText {
        active: tab.active
        id: remote
        anchors.fill: parent
        method: "sessions.diff"
        agentId: tab.agent.id || ""
        reloadKey: tab.agent.state
        emptyTitle: "No changes"
        emptyText: tab.agent.isScratch ? "Nothing has changed in this scratch folder yet." : "The workspace has no changes compared with the base branch."
        isEmpty: function(r) { return !r || !r.patch || r.patch.trim() === "" }
        delegate: DiffView {}
    }
    component DiffView: ColumnLayout {
        id: view
        property var result
        readonly property string patch: result && result.patch ? result.patch.replace(/\n$/, "") : ""
        /// "2 files, 31 lines added, 3 removed", counted from the patch.
        readonly property string counted: {
            let files = 0, added = 0, removed = 0
            for (const line of patch.split("\n")) {
                if (line.startsWith("diff ")) files++
                else if (line.startsWith("+") && !line.startsWith("+++")) added++
                else if (line.startsWith("-") && !line.startsWith("---")) removed++
            }
            return files + (files === 1 ? " file, " : " files, ") + added + (added === 1 ? " line added, " : " lines added, ") + removed + " removed"
        }
        spacing: 0
        Words {
            objectName: "diffSummary"
            Layout.fillWidth: true
            Layout.margins: Look.l
            Layout.topMargin: Look.m
            Layout.bottomMargin: Look.m
            quiet: true
            wrapMode: Text.Wrap
            text: "Changes compared with " + (view.result && view.result.base ? view.result.base : "base") + "\n" + view.counted
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
        // One text, so that lines can be selected together; long ones scroll sideways.
        Flickable {
            id: scroll
            objectName: "diffScroll"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            contentWidth: Math.max(width, Math.ceil(text.contentWidth) + Look.l * 2)
            contentHeight: text.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            acceptedButtons: Qt.NoButton // a drag selects; the wheel and the bars scroll
            QQC2.ScrollBar.vertical: ThinBar {}
            QQC2.ScrollBar.horizontal: ThinBar {}
            TextEdit {
                id: text
                objectName: "diffText"
                width: scroll.contentWidth
                padding: Look.s
                leftPadding: Look.l
                rightPadding: Look.l
                readOnly: true
                selectByMouse: true
                activeFocusOnTab: true
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.NoWrap
                text: view.patch
                color: Look.ink
                selectionColor: Brand.signalOrange
                selectedTextColor: Brand.carbon
                font.family: "monospace"
                font.pixelSize: Look.size(13)
                Accessible.name: "Changes"
            }
            DiffHighlighter {
                textDocument: text.textDocument
                added: Look.toneInk("good")
                removed: Look.toneInk("bad")
                hunk: Look.toneInk("info")
            }
        }
    }
}
