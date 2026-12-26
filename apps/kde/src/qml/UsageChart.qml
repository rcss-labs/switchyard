import QtQuick
import QtQuick.Layouts

/// Cost or tokens per day as bars, one colour per tool. Pointing at a day shows its figures.
Item {
    id: chart
    property var days: []
    property var ticks: []
    property string summary: ""
    property int hovered: -1
    readonly property color claudeColor: Brand.signalOrange
    readonly property color codexColor: Brand.infoBlue
    readonly property color otherColor: Look.edge
    /// The colours of the kinds beyond those two, in Core's order.
    readonly property var moreColors: ["#A869D6", "#C2477F", "#6B7A1F"]
    /// A segment's colour: "#RRGGBB" for a model; the word of a kind, or other.
    function colorOf(key) {
        if (key.charAt(0) === "#") return key
        if (key === "claude") return claudeColor
        if (key === "codex") return codexColor
        if (key === "other" || key === "") return otherColor
        const at = app.agentKinds.map(k => k.wire).filter(w => w !== "claude" && w !== "codex").indexOf(key)
        return moreColors[Math.max(0, at) % moreColors.length]
    }
    readonly property real axisWidth: Look.size(64)
    readonly property real labelHeight: Look.size(24)
    implicitHeight: Look.size(252)
    Accessible.role: Accessible.Graphic
    Accessible.name: "Usage per day"
    Accessible.description: summary

    Item {
        id: plot
        anchors { left: parent.left; right: parent.right; top: parent.top; bottom: parent.bottom; rightMargin: chart.axisWidth; bottomMargin: chart.labelHeight }
        Repeater {
            model: chart.ticks
            Item {
                required property var modelData
                width: plot.width
                y: plot.height * (1 - modelData.fraction)
                Rectangle {
                    width: parent.width; height: 1
                    color: Look.line
                }
                Words {
                    small: true; quiet: true
                    x: plot.width + Look.xs
                    anchors.verticalCenter: parent.verticalCenter
                    text: modelData.label
                }
            }
        }
        Row {
            id: bars
            anchors.fill: parent
            readonly property real slot: chart.days.length > 0 ? plot.width / chart.days.length : plot.width
            Repeater {
                model: chart.days
                Item {
                    id: bar
                    required property var modelData
                    required property int index
                    width: bars.slot
                    height: bars.height
                    opacity: chart.hovered < 0 || chart.hovered === index ? 1 : 0.45
                    // One segment per model (or per tool), stacked from the bottom.
                    Repeater {
                        model: bar.modelData.segments
                        Rectangle {
                            required property var modelData
                            anchors.horizontalCenter: parent.horizontalCenter
                            width: Math.max(1, bars.slot * 0.72)
                            height: Math.max(1, Math.round(modelData.height * plot.height))
                            y: plot.height - Math.round((modelData.bottom + modelData.height) * plot.height)
                            color: chart.colorOf(modelData.color)
                        }
                    }
                    // Labels under some of the days, far enough apart to read.
                    Words {
                        small: true; quiet: true
                        elide: Text.ElideNone
                        readonly property int every: Math.max(1, Math.ceil(Look.size(90) / Math.max(1, bars.slot)))
                        visible: bar.index % every === 0 && bar.x + implicitWidth < plot.width + chart.axisWidth
                        y: plot.height + Look.xs
                        x: bar.width / 2
                        text: bar.modelData.label
                    }
                }
            }
        }
        HoverHandler {
            id: hover
            onPointChanged: chart.hovered = hover.hovered && chart.days.length > 0 ? Math.max(0, Math.min(chart.days.length - 1, Math.floor(point.position.x / bars.slot))) : -1
            onHoveredChanged: if (!hovered) chart.hovered = -1
        }
    }
}
