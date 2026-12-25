import QtQuick
import QtQuick.Layouts

/// The chosen model: its share and how it compares with the time before, its busiest day, what its tokens were and the
/// agents that used it. All the figures come from UsageController.modelDetail.
ColumnLayout {
    id: detail
    property var usage
    readonly property var info: usage ? usage.modelDetail : ({})
    readonly property var days: info.days || []
    readonly property color accent: info.color || Brand.infoBlue
    property int hovered: -1
    readonly property var shown: hovered >= 0 && hovered < days.length ? days[hovered] : (info.busiest || ({}))
    spacing: Look.l

    Panel {
        title: detail.info.name || ""
        Layout.fillWidth: true
        trailing: Words { text: detail.info.tool || ""; quiet: true }
        Words {
            objectName: "modelSummary"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            quiet: true
            text: detail.info.summary || ""
        }
        RowLayout {
            Layout.fillWidth: true
            visible: detail.days.length > 0
            Words { text: detail.hovered < 0 ? "Busiest day" : ""; quiet: true }
            Words { text: detail.shown.label || ""; quiet: true }
            Item { Layout.fillWidth: true }
            Words { text: detail.shown.text || ""; font.features: { "tnum": 1 } }
        }
        Item {
            id: plot
            Layout.fillWidth: true
            Layout.preferredHeight: Look.size(18) * 4.5
            visible: detail.days.length > 0
            Accessible.role: Accessible.Graphic
            Accessible.name: (detail.info.name || "") + " per day"
            Row {
                anchors.fill: parent
                Repeater {
                    model: detail.days
                    Item {
                        required property var modelData
                        required property int index
                        width: plot.width / Math.max(1, detail.days.length)
                        height: plot.height
                        opacity: detail.hovered < 0 || detail.hovered === index ? 1 : 0.4
                        Rectangle {
                            anchors { horizontalCenter: parent.horizontalCenter; bottom: parent.bottom }
                            width: Math.max(1, parent.width * 0.7)
                            height: modelData.fraction > 0 ? Math.max(1, Math.round(modelData.fraction * parent.height)) : 0
                            color: detail.accent
                        }
                    }
                }
            }
            HoverHandler {
                id: pointer
                onPointChanged: detail.hovered = hovered && detail.days.length > 0 ? Math.max(0, Math.min(detail.days.length - 1, Math.floor(point.position.x / (plot.width / detail.days.length)))) : -1
                onHoveredChanged: if (!hovered) detail.hovered = -1
            }
        }
        RowLayout {
            Layout.fillWidth: true
            visible: detail.days.length > 2
            Words { text: detail.days.length > 0 ? detail.days[0].label : ""; small: true; quiet: true }
            Item { Layout.fillWidth: true }
            Words { text: detail.days.length > 0 ? detail.days[detail.days.length - 1].label : ""; small: true; quiet: true }
        }
        Rectangle { Layout.fillWidth: true; Layout.topMargin: Look.xs; Layout.bottomMargin: Look.xs; implicitHeight: 1; color: Look.line }
        Words { text: "What its tokens were"; font.weight: Font.DemiBold }
        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: Look.s
            Row {
                anchors.fill: parent
                spacing: 2
                Repeater {
                    model: detail.info.parts || []
                    Rectangle {
                        required property var modelData
                        required property int index
                        height: parent.height
                        width: Math.max(3, (parent.width - ((detail.info.parts || []).length - 1) * 2) * modelData.fraction)
                        radius: 2
                        color: Qt.alpha(detail.accent, modelData.strength)
                    }
                }
            }
        }
        Repeater {
            model: detail.info.parts || []
            RowLayout {
                required property var modelData
                Layout.fillWidth: true
                spacing: Look.s
                Swatch { mark: detail.accent; strength: modelData.strength }
                Words { text: modelData.name; Layout.fillWidth: true; elide: Text.ElideRight }
                Words { text: modelData.text; font.features: { "tnum": 1 } }
                Words { text: modelData.share; quiet: true; Layout.minimumWidth: Look.size(18) * 2.4; horizontalAlignment: Text.AlignRight; font.features: { "tnum": 1 } }
            }
        }
        Rectangle { Layout.fillWidth: true; Layout.topMargin: Look.xs; Layout.bottomMargin: Look.xs; implicitHeight: 1; color: Look.line }
        FactRow { name: "Agents that used it"; value: detail.info.agentsCount || "" }
        FactRow { name: "Average cost per agent"; value: detail.info.averageCost || "" }
    }

    Panel {
        title: "Agents that used " + (detail.info.name || "")
        Layout.fillWidth: true
        Repeater {
            model: detail.info.topAgents || []
            ColumnLayout {
                required property var modelData
                Layout.fillWidth: true
                spacing: 2
                RowLayout {
                    Layout.fillWidth: true
                    Words { text: modelData.name; elide: Text.ElideRight; Layout.fillWidth: true }
                    Words { text: modelData.text; font.features: { "tnum": 1 }; opacity: text === "Not available" ? 0.6 : 1 }
                }
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: Look.s
                    radius: height / 2
                    color: Look.line
                    Rectangle { width: Math.max(2, parent.width * modelData.bar); height: parent.height; radius: height / 2; color: detail.accent }
                }
            }
        }
    }
}
