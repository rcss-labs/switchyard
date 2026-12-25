import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// A read-only table over a RowsModel that never scrolls sideways: the columns share the width by weight, and the
/// least important ones are left out when the window is narrow. Clicking a heading sorts; clicking a row selects it.
ColumnLayout {
    id: table
    property var model
    /// [{weight, min, hideUnder}] per column; hideUnder is the table width below which the column is left out.
    property var columns: []
    property string selectedId: ""
    property bool selectable: false
    property bool sortable: true
    /// False under another table that has the same columns and already shows their titles.
    property bool showHeader: true
    property real rowHeight: Look.size(34)
    property Component graphDelegate: null
    signal rowClicked(string rowId)
    spacing: 0

    FontMetrics { id: headingFont; font.pixelSize: Look.small; font.weight: Font.DemiBold }
    /// The width a heading needs to be shown whole: its text, the gaps and the arrow that marks the sorted column.
    function headingWidth(title) {
        return Math.ceil(headingFont.advanceWidth(title)) + Look.m + Look.size(16) // the room of the sort arrow is always kept
    }
    readonly property var widths: {
        const total = Math.max(1, width)
        const titles = showHeader && model && model.titles ? model.titles : []
        const need = columns.map((c, i) => Math.max(c.min, i < titles.length ? headingWidth(titles[i]) : 0))
        const shown = columns.map(c => !(c.hideUnder && total < c.hideUnder))
        const sum = () => need.reduce((a, w, i) => a + (shown[i] ? w : 0), 0)
        // A heading is never cut: when the columns do not fit, the ones that go first in a narrow window go now.
        const order = columns.map((c, i) => i).filter(i => columns[i].hideUnder).sort((x, y) => columns[y].hideUnder - columns[x].hideUnder)
        for (const i of order) { if (sum() <= total) break; shown[i] = false }
        let weights = 0
        columns.forEach((c, i) => { if (shown[i]) weights += c.weight })
        const extra = Math.max(0, total - sum())
        return columns.map((c, i) => shown[i] ? need[i] + extra * c.weight / Math.max(1, weights) : 0)
    }
    onWidthsChanged: view.forceLayout()

    QQC2.HorizontalHeaderView {
        id: header
        visible: table.showHeader
        Layout.fillWidth: true
        syncView: view
        clip: true
        delegate: Rectangle {
            id: cell
            required property var model
            required property int column
            implicitHeight: table.rowHeight
            color: "transparent"
            clip: true
            readonly property bool sorted: table.model && table.model.sortColumn === column
            Words {
                anchors { left: parent.left; right: arrow.left; verticalCenter: parent.verticalCenter; leftMargin: Look.xs; rightMargin: 2 }
                text: cell.model.display
                small: true
                quiet: true
                font.weight: Font.DemiBold
            }
            Glyph {
                id: arrow
                visible: cell.sorted
                anchors { right: parent.right; verticalCenter: parent.verticalCenter; rightMargin: Look.xs }
                size: 14
                width: implicitWidth; height: width
                source: table.model && table.model.sortDescending ? "arrow-down" : "arrow-up"
            }
            MouseArea { anchors.fill: parent; enabled: table.sortable; cursorShape: Qt.PointingHandCursor; onClicked: table.model.sortBy(cell.column) }
            Accessible.role: Accessible.ColumnHeader
            Accessible.name: cell.model.display + (sorted ? (table.model.sortDescending ? ", sorted largest first" : ", sorted smallest first") : "")
        }
    }
    Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line; visible: table.showHeader }
    TableView {
        id: view
        Layout.fillWidth: true
        Layout.preferredHeight: table.rowHeight * Math.max(0, rows)
        interactive: false
        clip: true
        model: table.model
        columnWidthProvider: function(c) { return table.widths[c] !== undefined ? table.widths[c] : 0 }
        rowHeightProvider: function() { return table.rowHeight }
        delegate: Rectangle {
            id: cellItem
            required property int row
            required property int column
            required property string text
            required property var samples
            required property bool accent
            required property string mark
            required property string rowId
            implicitHeight: table.rowHeight
            clip: true
            readonly property bool picked: table.selectable && table.selectedId === rowId
            color: picked ? Look.pick : "transparent"
            Rectangle { width: parent.width; height: 1; color: Look.line; anchors.bottom: parent.bottom }
            Loader {
                anchors { fill: parent; leftMargin: Look.xs; rightMargin: Look.xs }
                sourceComponent: table.model && table.model.graphColumn === cellItem.column ? graph : label
            }
            Component {
                id: label
                RowLayout {
                    spacing: Look.xs
                    Swatch { visible: cellItem.mark !== ""; mark: cellItem.mark; round: cellItem.column !== 0; Layout.alignment: Qt.AlignVCenter } // a square marks a name, a dot a state
                    Words {
                        Layout.fillWidth: true
                        text: cellItem.text
                        font.pixelSize: Look.size(13)
                        verticalAlignment: Text.AlignVCenter
                        color: cellItem.accent ? Look.toneInk("attention") : Look.ink
                        opacity: cellItem.text === "Not available" ? 0.6 : 1
                    }
                }
            }
            Component {
                id: graph
                MiniGraph {
                    samples: cellItem.samples
                    lineColor: cellItem.mark !== "" ? tint.resolved : Brand.signalOrange
                    anchors.verticalCenter: parent ? parent.verticalCenter : undefined
                    height: parent ? parent.height - Look.xs * 2 : 0
                    Swatch { id: tint; visible: false; mark: cellItem.mark }
                }
            }
            MouseArea { anchors.fill: parent; enabled: table.selectable; onClicked: table.rowClicked(cellItem.rowId) }
        }
    }
}
