import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Cost or tokens per day as bars, one colour per tool. Pointing at a day shows its figures.
Item {
    id: chart
    property var days: []
    property var ticks: []
    property string summary: ""
    property int hovered: -1
    readonly property color claudeColor: Brand.signalOrange
    readonly property color codexColor: Kirigami.Theme.highlightColor
    readonly property color otherColor: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.35)
    readonly property real axisWidth: Kirigami.Units.gridUnit * 3.4
    readonly property real labelHeight: Kirigami.Units.gridUnit * 1.4
    implicitHeight: Kirigami.Units.gridUnit * 14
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
                    color: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.12)
                }
                QQC2.Label {
                    textFormat: Text.PlainText
                    x: plot.width + Kirigami.Units.smallSpacing
                    anchors.verticalCenter: parent.verticalCenter
                    text: modelData.label
                    font: Kirigami.Theme.smallFont
                    opacity: 0.7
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
                    Rectangle {
                        id: claude
                        anchors { horizontalCenter: parent.horizontalCenter; bottom: parent.bottom }
                        width: Math.max(1, bars.slot * 0.72)
                        height: Math.round(bar.modelData.claudeFraction * plot.height)
                        color: chart.claudeColor
                    }
                    Rectangle {
                        id: codex
                        anchors { horizontalCenter: parent.horizontalCenter; bottom: claude.top }
                        width: claude.width
                        height: Math.round(bar.modelData.codexFraction * plot.height)
                        color: chart.codexColor
                    }
                    // Sessions that are no longer listed: their tool is not known.
                    Rectangle {
                        anchors { horizontalCenter: parent.horizontalCenter; bottom: codex.top }
                        width: claude.width
                        height: Math.round(bar.modelData.otherFraction * plot.height)
                        color: chart.otherColor
                    }
                    // Labels under some of the days, far enough apart to read.
                    QQC2.Label {
                        textFormat: Text.PlainText
                        readonly property int every: Math.max(1, Math.ceil(Kirigami.Units.gridUnit * 5 / Math.max(1, bars.slot)))
                        visible: bar.index % every === 0 && bar.x + implicitWidth < plot.width + chart.axisWidth
                        y: plot.height + Kirigami.Units.smallSpacing
                        x: bar.width / 2
                        text: bar.modelData.label
                        font: Kirigami.Theme.smallFont
                        opacity: 0.7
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
