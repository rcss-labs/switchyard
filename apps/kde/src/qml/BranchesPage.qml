import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// The branches of all agents, by repository (app.branches). Read only while this screen is on show.
Rectangle {
    id: page
    objectName: "branchesPage"
    signal openAgent(string id)
    color: Look.page
    Accessible.name: "Branches"
    readonly property var view: app.branches.revision >= 0 ? app.branches.view : ({})

    readonly property bool shown: visible && app.windowShown
    onShownChanged: app.branches.setShown(shown)
    Component.onCompleted: app.branches.setShown(shown)
    Component.onDestruction: app.branches.setShown(false)

    // Room at the sides of the column, so that nothing lies under the scroll bar.
    readonly property real columnWidth: Math.min(1100, width - Look.xl * 2)

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            objectName: "branchesHeader"
            title: "Branches"
            sub: "The branches your agents work on, by repository"
        }
        FilterBar {
            Words { text: "Sort by"; quiet: true; height: Look.control; verticalAlignment: Text.AlignVCenter }
            Segments {
                prefix: "branchSort_"
                Accessible.name: "Sort by"
                options: [{ id: "needs", label: "Needs you first" }, { id: "agent", label: "Agent" }, { id: "branch", label: "Branch" },
                          { id: "base", label: "Behind" }, { id: "changes", label: "Changes" }, { id: "commit", label: "Last commit" }]
                current: page.view.sort || "needs"
                onPicked: (id) => app.branches.setSort(id === "needs" ? "" : id)
            }
        }
        PlainLine { objectName: "branchesError"; Layout.fillWidth: true; Layout.margins: Look.l; Layout.leftMargin: Look.xl; color: Look.toneInk("bad"); text: page.view.error || "" }
        PlainLine { objectName: "branchesNotListed"; Layout.fillWidth: true; Layout.margins: Look.l; Layout.leftMargin: Look.xl; text: page.view.notListed || "" }
        PlainLine {
            Layout.fillWidth: true
            Layout.margins: Look.l
            Layout.leftMargin: Look.xl
            color: Look.quiet
            text: page.view.empty ? "No agent has a folder with a branch." : page.view.loaded || page.view.error ? "" : "Reading the branches\u2026"
        }
        ListView {
            id: list
            objectName: "branchesList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: app.branches.rowIds
            spacing: Look.s
            topMargin: Look.l
            bottomMargin: Look.xl
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: ThinBar {}
            delegate: T.ItemDelegate {
                id: delegate
                required property string copyId
                readonly property var row: app.branches.revision >= 0 ? app.branches.item(copyId) : ({})
                readonly property bool repo: row.kind === "repo"
                objectName: "branch_" + copyId
                // A list puts its rows at its left edge: the row is as wide as the list, and the column is inside it.
                width: list.width
                readonly property real side: (list.width - page.columnWidth) / 2
                leftInset: side; rightInset: side
                implicitHeight: implicitContentHeight + topPadding + bottomPadding
                topPadding: repo ? Look.s : Look.m; bottomPadding: repo ? 0 : Look.m
                leftPadding: side + (repo ? 0 : Look.l); rightPadding: side + (repo ? 0 : Look.m)
                hoverEnabled: true
                background: Rectangle {
                    visible: !delegate.repo || delegate.visualFocus
                    radius: Look.cardRadius
                    color: delegate.repo ? "transparent" : delegate.hovered ? Look.hover : Look.card
                    border.width: delegate.visualFocus ? 2 : 1
                    border.color: delegate.visualFocus ? Look.focus : Look.line
                }
                onClicked: if (!repo) page.openAgent(row.sessionId)
                Accessible.name: repo ? (row.name || "") : (row.agent || "") + ", " + (row.branch || "")
                contentItem: ColumnLayout {
                    spacing: 0
                    RowLayout {
                        visible: delegate.repo
                        Layout.fillWidth: true
                        spacing: Look.m
                        Words { text: (delegate.row.name || "") + (delegate.row.host ? " on " + delegate.row.host : ""); Layout.fillWidth: true; font.pixelSize: Look.size(15); font.weight: Font.DemiBold }
                        ActionButton {
                            objectName: "fetch_" + delegate.copyId
                            visible: delegate.row.canFetch === true
                            enabled: !delegate.row.fetching
                            text: delegate.row.fetching ? "Fetching\u2026" : "Fetch"
                            icon.name: "view-refresh"
                            onClicked: app.branches.fetch(delegate.copyId)
                        }
                    }
                    PlainLine { visible: delegate.repo && text !== ""; Layout.fillWidth: true; color: Look.quiet; font.pixelSize: Look.small; text: delegate.row.fetched || "" }
                    PlainLine { visible: delegate.repo && text !== ""; Layout.fillWidth: true; color: Look.toneInk("bad"); text: delegate.repo ? (delegate.row.error || "") : "" }
                    ColumnLayout {
                        visible: !delegate.repo
                        Layout.fillWidth: true
                        spacing: Look.xs
                        // One line a branch, in columns of fixed widths; what warns is below it.
                        Item {
                            id: line
                            objectName: delegate.repo ? "" : "branchLine_" + delegate.copyId
                            Layout.fillWidth: true
                            implicitHeight: Look.control
                            readonly property real buttons: Look.size(126)
                            readonly property real free: Math.max(0, width - buttons)
                            component Cell: Words {
                                property real from: 0
                                property real share: 0
                                x: Math.round(line.free * from)
                                width: Math.round(line.free * share) - Look.s
                                height: parent.height
                                verticalAlignment: Text.AlignVCenter
                                font.pixelSize: Look.size(13)
                                maximumLineCount: 1
                                HoverHandler { id: over }
                                QQC2.ToolTip.text: app.plainText(text)
                                QQC2.ToolTip.visible: over.hovered && truncated
                            }
                            Cell { objectName: "cellAgent"; share: 0.2; font.weight: Font.DemiBold; text: (delegate.row.agent || "") + (delegate.row.state ? " \u00b7 " + delegate.row.state : "") }
                            Cell { objectName: "cellBranch"; from: 0.2; share: 0.19; font.family: "monospace"; text: delegate.row.branch || "" }
                            Cell { objectName: "cellBase"; from: 0.39; share: 0.15; text: delegate.row.base || "" }
                            Cell { objectName: "cellRemote"; from: 0.54; share: 0.13; text: delegate.row.remote || "" }
                            Cell { objectName: "cellChanges"; from: 0.67; share: 0.15; text: delegate.row.changes || "" }
                            Cell { objectName: "cellCommit"; from: 0.82; share: 0.18; color: Look.quiet; text: delegate.row.commit || "" }
                            ActionButton {
                                kind: "ghost"
                                objectName: "branchPull_" + delegate.copyId
                                x: line.free
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.min(implicitWidth, line.buttons - copy.width)
                                height: parent.height
                                clip: true
                                visible: !!delegate.row.pull
                                text: delegate.row.pull || ""
                                onClicked: app.openAgent(delegate.row.sessionId, "pull")
                            }
                            ActionButton {
                                id: copy
                                objectName: "copyBranch_" + delegate.copyId
                                anchors.right: parent.right
                                height: parent.height
                                visible: !!delegate.row.branchName
                                kind: "ghost"
                                icon.name: "edit-copy"
                                tip: "Copy branch name"
                                onClicked: app.branches.copyBranch(delegate.copyId)
                            }
                        }
                        PlainLine {
                            objectName: "branchWarnings_" + delegate.copyId
                            Layout.fillWidth: true
                            color: Look.toneInk("attention")
                            font.pixelSize: Look.small
                            text: delegate.repo ? "" : [delegate.row.inProgress || ""].concat(delegate.row.notes || []).filter(t => t !== "").join(" \u00b7 ")
                        }
                    }
                }
            }
        }
    }
}
