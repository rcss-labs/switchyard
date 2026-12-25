import QtQuick
import QtQuick.Layouts
import Switchyard.Native

/// One resource over time: grey is the whole computer, orange every agent, blue the chosen session. The newest
/// figure is at the top right; pointing at the graph shows the figures at that time.
Panel {
    id: card
    property var graph: ({})
    property int graphIndex: 0
    property real plotHeight: Look.size(18) * 6
    property var hoverInfo: null
    readonly property color allColor: Qt.alpha(Look.ink, 0.55)
    readonly property color agentsColor: Brand.signalOrange
    readonly property color selectedColor: Brand.infoBlue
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
        Words { text: card.graph.title || ""; font.pixelSize: Look.size(15); font.weight: Font.DemiBold }
        Words { visible: card.hoverInfo !== null; text: card.hoverInfo ? card.hoverInfo.time : ""; quiet: true; small: true }
        Item { Layout.fillWidth: true }
        Words {
            objectName: "graphCurrent"
            text: card.hoverInfo && card.graph.series ? card.figure(card.graph.series[0]) : (card.graph.current || "")
            font.pixelSize: Look.size(20)
            font.weight: Font.DemiBold
            opacity: text === "Not available" ? 0.6 : 1
        }
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: Look.xs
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
                gridColor: Qt.alpha(Look.ink, 0.10)
                ruleColor: Qt.alpha(Look.ink, 0.5)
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
            Layout.preferredWidth: Look.size(18) * 3.6
            Layout.preferredHeight: card.plotHeight
            Repeater {
                model: card.graph.ticks || []
                Words {
                    required property var modelData
                    y: Math.max(0, Math.min(parent.height - height, (1 - modelData.fraction) * parent.height - height / 2))
                    text: modelData.label
                    small: true
                    quiet: true
                }
            }
        }
    }
    RowLayout {
        Layout.fillWidth: true
        Layout.rightMargin: Look.size(18) * 3.6 + Look.xs
        Repeater {
            model: card.graph.xLabels || []
            Words {
                required property var modelData
                required property int index
                Layout.fillWidth: true
                text: modelData.label
                small: true
                quiet: true
                horizontalAlignment: index === 0 ? Text.AlignLeft : index === 1 ? Text.AlignHCenter : Text.AlignRight
            }
        }
    }
    Flow {
        Layout.fillWidth: true
        spacing: Look.m
        Repeater {
            model: card.graph.series || []
            RowLayout {
                required property var modelData
                spacing: Look.xs
                Rectangle { width: Look.s; height: width; radius: width / 2; color: card.colorFor(modelData.key) }
                Words { text: modelData.label; quiet: true; small: true; Layout.maximumWidth: Look.size(162) }
                Words { text: card.figure(modelData); small: true; opacity: text === "Not available" ? 0.6 : 1 }
            }
        }
    }
}
