import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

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
    property real rowHeight: Kirigami.Units.gridUnit * 1.9
    property Component graphDelegate: null
    signal rowClicked(string rowId)
    spacing: 0

    FontMetrics { id: headingFont; font.bold: true }
    /// The width a heading needs to be shown whole: its text, the gaps and the arrow that marks the sorted column.
    function headingWidth(title) {
        return Math.ceil(headingFont.advanceWidth(title)) + Kirigami.Units.smallSpacing * 3 + Kirigami.Units.iconSizes.small // the room of the sort arrow is always kept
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
            color: Kirigami.Theme.alternateBackgroundColor
            clip: true
            readonly property bool sorted: table.model && table.model.sortColumn === column
            QQC2.Label {
                textFormat: Text.PlainText
                anchors { left: parent.left; right: arrow.left; verticalCenter: parent.verticalCenter; leftMargin: Kirigami.Units.smallSpacing; rightMargin: 2 }
                text: cell.model.display
                font.bold: true
                elide: Text.ElideRight
            }
            Kirigami.Icon {
                id: arrow
                visible: cell.sorted
                anchors { right: parent.right; verticalCenter: parent.verticalCenter; rightMargin: Kirigami.Units.smallSpacing }
                width: Kirigami.Units.iconSizes.small; height: width
                source: table.model && table.model.sortDescending ? "arrow-down" : "arrow-up"
            }
            Kirigami.Separator { anchors { right: parent.right; top: parent.top; bottom: parent.bottom } visible: false }
            MouseArea { anchors.fill: parent; enabled: table.sortable; cursorShape: Qt.PointingHandCursor; onClicked: table.model.sortBy(cell.column) }
            Accessible.role: Accessible.ColumnHeader
            Accessible.name: cell.model.display + (sorted ? (table.model.sortDescending ? ", sorted largest first" : ", sorted smallest first") : "")
        }
    }
    Kirigami.Separator { Layout.fillWidth: true; visible: table.showHeader }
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
            color: picked ? Qt.rgba(Kirigami.Theme.highlightColor.r, Kirigami.Theme.highlightColor.g, Kirigami.Theme.highlightColor.b, 0.22)
                 : cellItem.row % 2 === 1 ? Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.04) : "transparent"
            Loader {
                anchors { fill: parent; leftMargin: Kirigami.Units.smallSpacing; rightMargin: Kirigami.Units.smallSpacing }
                sourceComponent: table.model && table.model.graphColumn === cellItem.column ? graph : label
            }
            Component {
                id: label
                RowLayout {
                    spacing: Kirigami.Units.smallSpacing
                    Swatch { visible: cellItem.mark !== ""; mark: cellItem.mark; round: cellItem.column !== 0; Layout.alignment: Qt.AlignVCenter } // a square marks a name, a dot a state
                    QQC2.Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: cellItem.text
                        verticalAlignment: Text.AlignVCenter
                        elide: Text.ElideRight
                        color: cellItem.accent ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.textColor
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
                    height: parent ? parent.height - Kirigami.Units.smallSpacing * 2 : 0
                    Swatch { id: tint; visible: false; mark: cellItem.mark }
                }
            }
            MouseArea { anchors.fill: parent; enabled: table.selectable; onClicked: table.rowClicked(cellItem.rowId) }
        }
    }
}
