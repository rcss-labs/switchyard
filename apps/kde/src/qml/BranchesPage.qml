import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The branches of all agents, by repository (app.branches). Read only while this screen is on show.
Kirigami.Page {
    id: page
    objectName: "branchesPage"
    signal openAgent(string id)
    padding: 0
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    Accessible.name: "Branches"
    readonly property var view: app.branches.revision >= 0 ? app.branches.view : ({})

    readonly property bool shown: visible && app.windowShown
    onShownChanged: app.branches.setShown(shown)
    Component.onCompleted: app.branches.setShown(shown)
    Component.onDestruction: app.branches.setShown(false)

    header: QQC2.ToolBar {
        position: QQC2.ToolBar.Header
        contentItem: Flow {
            spacing: Kirigami.Units.smallSpacing
            Kirigami.Heading { level: 3; text: "Branches"; rightPadding: Kirigami.Units.largeSpacing }
            Repeater {
                model: [["", "Needs you first"], ["agent", "Agent"], ["branch", "Branch"], ["base", "Behind"], ["changes", "Changes"], ["commit", "Last commit"]]
                QQC2.ToolButton {
                    required property var modelData
                    objectName: "branchSort_" + (modelData[0] || "needs")
                    text: modelData[1]
                    checkable: true
                    checked: (page.view.sort || "") === modelData[0]
                    onClicked: app.branches.setSort(modelData[0])
                }
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PlainLine { objectName: "branchesError"; Layout.fillWidth: true; Layout.margins: Kirigami.Units.largeSpacing; color: Kirigami.Theme.negativeTextColor; text: page.view.error || "" }
        PlainLine { objectName: "branchesNotListed"; Layout.fillWidth: true; Layout.margins: Kirigami.Units.largeSpacing; text: page.view.notListed || "" }
        PlainLine {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            opacity: 0.7
            text: page.view.empty ? "No agent has a folder with a branch." : page.view.loaded || page.view.error ? "" : "Reading the branches\u2026"
        }
        ListView {
            id: list
            objectName: "branchesList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: app.branches.rowIds
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            delegate: QQC2.ItemDelegate {
                id: delegate
                required property string copyId
                readonly property var row: app.branches.revision >= 0 ? app.branches.item(copyId) : ({})
                readonly property bool repo: row.kind === "repo"
                objectName: "branch_" + copyId
                width: list.width
                font: Kirigami.Theme.defaultFont
                onClicked: if (!repo) page.openAgent(row.sessionId)
                Accessible.name: repo ? (row.name || "") : (row.agent || "") + ", " + (row.branch || "")
                contentItem: ColumnLayout {
                    spacing: 0
                    RowLayout {
                        visible: delegate.repo
                        Layout.fillWidth: true
                        Layout.topMargin: Kirigami.Units.largeSpacing
                        Kirigami.Heading { level: 4; textFormat: Text.PlainText; text: (delegate.row.name || "") + (delegate.row.host ? " on " + delegate.row.host : ""); Layout.fillWidth: true; elide: Text.ElideRight }
                        QQC2.Button {
                            objectName: "fetch_" + delegate.copyId
                            visible: delegate.row.canFetch === true
                            enabled: !delegate.row.fetching
                            text: delegate.row.fetching ? "Fetching\u2026" : "Fetch"
                            icon.name: "view-refresh"
                            onClicked: app.branches.fetch(delegate.copyId)
                        }
                    }
                    PlainLine { visible: delegate.repo && text !== ""; Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: delegate.row.fetched || "" }
                    PlainLine { visible: delegate.repo && text !== ""; Layout.fillWidth: true; color: Kirigami.Theme.negativeTextColor; text: delegate.repo ? (delegate.row.error || "") : "" }
                    ColumnLayout {
                        visible: !delegate.repo
                        Layout.fillWidth: true
                        Layout.leftMargin: Kirigami.Units.largeSpacing
                        spacing: 0
                        // One line a branch, in columns of fixed widths; what warns is below it.
                        Item {
                            id: line
                            objectName: delegate.repo ? "" : "branchLine_" + delegate.copyId
                            Layout.fillWidth: true
                            implicitHeight: Math.round(Kirigami.Units.gridUnit * 1.8)
                            readonly property real buttons: Kirigami.Units.gridUnit * 7
                            readonly property real free: Math.max(0, width - buttons)
                            component Cell: QQC2.Label {
                                property real from: 0
                                property real share: 0
                                x: Math.round(line.free * from)
                                width: Math.round(line.free * share) - Kirigami.Units.smallSpacing
                                height: parent.height
                                verticalAlignment: Text.AlignVCenter
                                textFormat: Text.PlainText
                                elide: Text.ElideRight
                                maximumLineCount: 1
                                HoverHandler { id: over }
                                QQC2.ToolTip.text: app.plainText(text)
                                QQC2.ToolTip.visible: over.hovered && truncated
                            }
                            Cell { objectName: "cellAgent"; share: 0.2; font.bold: true; text: (delegate.row.agent || "") + (delegate.row.state ? " \u00b7 " + delegate.row.state : "") }
                            Cell { objectName: "cellBranch"; from: 0.2; share: 0.19; font.family: "monospace"; text: delegate.row.branch || "" }
                            Cell { objectName: "cellBase"; from: 0.39; share: 0.15; text: delegate.row.base || "" }
                            Cell { objectName: "cellRemote"; from: 0.54; share: 0.13; text: delegate.row.remote || "" }
                            Cell { objectName: "cellChanges"; from: 0.67; share: 0.15; text: delegate.row.changes || "" }
                            Cell { objectName: "cellCommit"; from: 0.82; share: 0.18; opacity: 0.7; text: delegate.row.commit || "" }
                            QQC2.ToolButton {
                                objectName: "branchPull_" + delegate.copyId
                                x: line.free
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.min(implicitWidth, line.buttons - copy.width)
                                height: parent.height
                                visible: !!delegate.row.pull
                                text: delegate.row.pull || ""
                                onClicked: app.openAgent(delegate.row.sessionId, "pull")
                            }
                            QQC2.ToolButton {
                                id: copy
                                objectName: "copyBranch_" + delegate.copyId
                                anchors.right: parent.right
                                height: parent.height
                                visible: !!delegate.row.branchName
                                icon.name: "edit-copy"
                                text: "Copy branch name"
                                display: QQC2.AbstractButton.IconOnly
                                Accessible.name: text
                                onClicked: app.branches.copyBranch(delegate.copyId)
                                QQC2.ToolTip.text: text
                                QQC2.ToolTip.visible: hovered
                            }
                        }
                        PlainLine {
                            objectName: "branchWarnings_" + delegate.copyId
                            Layout.fillWidth: true
                            color: Kirigami.Theme.neutralTextColor
                            font: Kirigami.Theme.smallFont
                            text: delegate.repo ? "" : [delegate.row.inProgress || ""].concat(delegate.row.notes || []).filter(t => t !== "").join(" \u00b7 ")
                        }
                    }
                }
            }
        }
    }
}
