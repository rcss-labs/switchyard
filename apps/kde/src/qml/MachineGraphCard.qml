import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Switchyard.Native
import org.kde.kirigami as Kirigami

/// One resource over time: grey is the whole computer, orange every agent, blue the chosen session. The newest
/// figure is at the top right; pointing at the graph shows the figures at that time.
Panel {
    id: card
    property var graph: ({})
    property int graphIndex: 0
    property real plotHeight: Kirigami.Units.gridUnit * 6
    property var hoverInfo: null
    readonly property color allColor: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.55)
    readonly property color agentsColor: Brand.signalOrange
    readonly property color selectedColor: Kirigami.Theme.highlightColor
    function colorFor(key) { return key === "all" ? allColor : key === "agents" ? agentsColor : selectedColor }
    // The figures under the pointer belong to the series of the moment they were read; a series that is not among
    // them (the data changed under the pointer) falls back to its newest figure instead of failing.
    function figure(item) {
        if (!item) return ""
        const shown = hoverInfo ? hoverInfo.items.find(i => i.key === item.key) : undefined
        return shown ? shown.text : item.current
    }
    // New figures arrive while the pointer rests: read them again, so the values and the line follow the data.
    onGraphChanged: if (pointer.hovered && plot.width > 0) hoverInfo = app.machine.hover(graphIndex, pointer.point.position.x / plot.width)

    Accessible.role: Accessible.Grouping
    Accessible.name: graph.title || ""

    RowLayout {
        Layout.fillWidth: true
        Kirigami.Heading { textFormat: Text.PlainText; level: 4; text: card.graph.title || ""; font.bold: true }
        QQC2.Label { textFormat: Text.PlainText; visible: card.hoverInfo !== null; text: card.hoverInfo ? card.hoverInfo.time : ""; opacity: 0.7 }
        Item { Layout.fillWidth: true }
        QQC2.Label {
            textFormat: Text.PlainText
            objectName: "graphCurrent"
            text: card.hoverInfo && card.graph.series ? card.figure(card.graph.series[0]) : (card.graph.current || "")
            font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.4
            font.weight: Font.DemiBold
            opacity: text === "Not available" ? 0.6 : 1
        }
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        Item {
            id: plot
            Layout.fillWidth: true
            Layout.preferredHeight: card.plotHeight
            Accessible.role: Accessible.Graphic
            Accessible.name: (card.graph.title || "") + " history"
            Accessible.description: {
                if (!card.graph.series) return ""
                return card.graph.series.map(s => s.label + " " + s.current).join(", ") + ", now"
            }
            LineGraph {
                anchors.fill: parent
                maxValue: card.graph.max || 1
                gridColor: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.10)
                ruleColor: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.5)
                hoverFraction: card.hoverInfo ? card.hoverInfo.fraction : -1
                lines: (card.graph.series || []).map(s => ({ color: card.colorFor(s.key), values: s.values }))
            }
            HoverHandler {
                id: pointer
                onPointChanged: if (hovered && plot.width > 0) card.hoverInfo = app.machine.hover(card.graphIndex, point.position.x / plot.width)
                onHoveredChanged: if (!hovered) card.hoverInfo = null
            }
        }
        Item {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 3.6
            Layout.preferredHeight: card.plotHeight
            Repeater {
                model: card.graph.ticks || []
                QQC2.Label {
                    textFormat: Text.PlainText
                    required property var modelData
                    y: Math.max(0, Math.min(parent.height - height, (1 - modelData.fraction) * parent.height - height / 2))
                    text: modelData.label
                    font: Kirigami.Theme.smallFont
                    opacity: 0.7
                }
            }
        }
    }
    RowLayout {
        Layout.fillWidth: true
        Layout.rightMargin: Kirigami.Units.gridUnit * 3.6 + Kirigami.Units.smallSpacing
        Repeater {
            model: card.graph.xLabels || []
            QQC2.Label {
                textFormat: Text.PlainText
                required property var modelData
                required property int index
                Layout.fillWidth: true
                text: modelData.label
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                horizontalAlignment: index === 0 ? Text.AlignLeft : index === 1 ? Text.AlignHCenter : Text.AlignRight
            }
        }
    }
    Flow {
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing
        Repeater {
            model: card.graph.series || []
            RowLayout {
                required property var modelData
                spacing: Kirigami.Units.smallSpacing
                Rectangle { width: Kirigami.Units.smallSpacing * 1.6; height: width; radius: width / 2; color: card.colorFor(modelData.key) }
                QQC2.Label { textFormat: Text.PlainText; text: modelData.label; opacity: 0.7; elide: Text.ElideRight; Layout.maximumWidth: Kirigami.Units.gridUnit * 9 }
                QQC2.Label { textFormat: Text.PlainText; text: card.figure(modelData); opacity: text === "Not available" ? 0.6 : 1 }
            }
        }
    }
}
