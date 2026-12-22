import QtQuick
import Switchyard.Native
import org.kde.kirigami as Kirigami

/// A history small enough for a table row. `samples` are numbers; null is a gap.
Item {
    id: mini
    property var samples: []
    property string what: "Processor"
    property color lineColor: Brand.signalOrange
    readonly property real ceiling: {
        let m = 10
        for (const v of samples) if (v !== null && v !== undefined && v > m) m = v
        return m * 1.1
    }
    implicitHeight: Kirigami.Units.gridUnit
    implicitWidth: Kirigami.Units.gridUnit * 8
    Accessible.role: Accessible.Graphic
    Accessible.name: what + " history"
    Accessible.description: samples.length === 0 ? "Not available" : "Newest figure " + (samples[samples.length - 1] === null || samples[samples.length - 1] === undefined ? "not available" : Math.round(samples[samples.length - 1]) + " percent")
    LineGraph {
        anchors.fill: parent
        gridLines: 0
        maxValue: mini.ceiling
        lineWidth: 1.25
        lines: [{ color: mini.lineColor, values: mini.samples }]
    }
}
