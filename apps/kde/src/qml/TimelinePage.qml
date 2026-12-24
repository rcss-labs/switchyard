import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Timeline: what every agent did, and above all when it waited for the owner and how long (docs/api.md, "Timeline").
Kirigami.Page {
    id: page
    objectName: "timelinePage"
    padding: 0
    readonly property var timeline: app.timeline
    readonly property bool dark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
    readonly property real nameWidth: Math.min(Kirigami.Units.gridUnit * 12, width * 0.24)
    readonly property real sumWidth: Math.min(Kirigami.Units.gridUnit * 11, width * 0.22)
    // The three rows have the same columns, so what is left for the time axis is the strip's width.
    readonly property real axisWidth: Math.max(50, strip.width)
    onAxisWidthChanged: timeline.setWidth(Math.round(axisWidth))
    Component.onCompleted: timeline.setWidth(Math.round(axisWidth))
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    Accessible.name: "Timeline"

    // Waiting for the owner is what one look should find: the only strong colour.
    function ink(kind) {
        if (kind === "waited") return Brand.signalOrange
        if (kind === "your_turn") return Brand.teal // "Finished, your turn", as in the sidebar
        if (kind === "worked") return page.dark ? "#6B8E4E" : "#8DB36B" // clearly not that teal
        if (kind === "review") return Qt.alpha(page.dark ? "#8FC0F5" : "#1F5A96", 0.55)
        if (kind === "limit") return page.dark ? "#C084FC" : "#7E22CE"
        if (kind === "failed") return page.dark ? "#FF8F85" : "#B3261E"
        return Qt.alpha(Kirigami.Theme.textColor, kind === "ended" ? 0.12 : 0.3)
    }
    component Tip: QQC2.ToolTip {
        id: tip
        contentItem: QQC2.Label { textFormat: Text.PlainText; text: tip.text; wrapMode: Text.Wrap }
    }
    component Hatch: Item {
        id: hatch
        clip: true
        Repeater {
            model: Math.min(400, Math.ceil((hatch.width + hatch.height) / 7))
            Rectangle {
                required property int index
                x: index * 7 - hatch.height / 2; y: hatch.height / 2 - height / 2
                width: 1; height: hatch.height * 1.5; rotation: 45
                color: Qt.alpha(Kirigami.Theme.textColor, 0.35)
            }
        }
        HoverHandler { id: over }
        Tip { visible: over.hovered; text: "Not recorded: Core did not run" }
    }

    header: QQC2.ToolBar {
        position: QQC2.ToolBar.Header
        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading { level: 3; text: "Timeline"; Layout.leftMargin: Kirigami.Units.smallSpacing }
            Repeater {
                model: [["6h", "6 hours"], ["24h", "24 hours"], ["7d", "7 days"], ["30d", "30 days"]]
                QQC2.Button {
                    required property var modelData
                    objectName: "span_" + modelData[0]
                    text: modelData[1]
                    checkable: true
                    checked: page.timeline.span === modelData[0]
                    onClicked: { page.timeline.span = modelData[0]; checked = Qt.binding(() => page.timeline.span === modelData[0]) }
                }
            }
            Item { Layout.fillWidth: true }
            QQC2.CheckBox { objectName: "onlyWaited"; text: "Only agents that waited for you"; checked: page.timeline.onlyWaited; onToggled: page.timeline.onlyWaited = checked }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label { objectName: "timelineSentence"; Layout.fillWidth: true;
            HoverHandler { id: sentenceOver }
            Tip { visible: sentenceOver.hovered && page.timeline.sentenceTip !== ""; text: page.timeline.sentenceTip }
            textFormat: Text.PlainText; wrapMode: Text.Wrap; font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.2; font.bold: true; text: page.timeline.sentence }
        QQC2.Label { Layout.fillWidth: true; visible: text !== ""; textFormat: Text.PlainText; wrapMode: Text.Wrap; color: Brand.tone(page.dark, "bad", Kirigami.Theme.textColor); text: page.timeline.problem }
        Flow {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            Repeater {
                model: [["waited", "waited for you"], ["your_turn", "your turn"], ["worked", "worked"], ["review", "in review"], ["limit", "limit"], ["failed", "failed"], ["ended", "ended"]]
                Row {
                    id: legend
                    required property var modelData
                    spacing: Kirigami.Units.smallSpacing
                    Rectangle { width: Kirigami.Units.gridUnit * 0.7; height: width; radius: 2; color: page.ink(legend.modelData[0]); anchors.verticalCenter: parent.verticalCenter }
                    QQC2.Label { text: legend.modelData[1]; opacity: 0.7; font: legend.modelData[0] === "your_turn" ? Kirigami.Theme.smallFont : Kirigami.Theme.defaultFont }
                }
            }
        }

        // Above the lanes: how many worked and how many waited at each moment. A drag over it keeps that span.
        RowLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { text: "At once"; opacity: 0.7; elide: Text.ElideRight; Layout.preferredWidth: page.nameWidth; Layout.minimumWidth: page.nameWidth; Layout.maximumWidth: page.nameWidth }
            Item {
                id: strip
                objectName: "timelineStrip"
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 2.5
                Repeater {
                    model: page.timeline.axis.atOnce || []
                    Item {
                        id: moment
                        required property var modelData
                        readonly property real unit: strip.height / page.timeline.axis.most
                        x: modelData.x * strip.width; width: modelData.width * strip.width; height: strip.height
                        Rectangle { width: parent.width; anchors.bottom: parent.bottom; height: moment.modelData.waiting * moment.unit; color: page.ink("waited") }
                        Rectangle { width: parent.width; y: strip.height - (moment.modelData.waiting + moment.modelData.working) * moment.unit; height: moment.modelData.working * moment.unit; color: page.ink("worked") }
                    }
                }
                Rectangle { visible: drag.pressed; height: parent.height; x: Math.min(drag.from, drag.mouseX); width: Math.abs(drag.mouseX - drag.from); color: Qt.alpha(Kirigami.Theme.highlightColor, 0.3) }
                MouseArea {
                    id: drag
                    property real from: 0
                    anchors.fill: parent
                    onPressed: (mouse) => from = mouse.x
                    onReleased: (mouse) => { if (Math.abs(mouse.x - from) > 5) page.timeline.zoom(from / width, mouse.x / width) }
                }
            }
            Item { Layout.preferredWidth: page.sumWidth; Layout.minimumWidth: page.sumWidth; Layout.maximumWidth: page.sumWidth }
        }
        RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Item { Layout.preferredWidth: page.nameWidth; Layout.minimumWidth: page.nameWidth; Layout.maximumWidth: page.nameWidth }
            Item {
                id: tickLine
                objectName: "timelineScale"
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit
                Repeater {
                    model: page.timeline.axis.ticks || []
                    QQC2.Label {
                        objectName: "tick"
                        required property var modelData
                        x: Math.max(0, Math.min(tickLine.width - width, modelData.x * tickLine.width - width / 2))
                        textFormat: Text.PlainText; text: modelData.text; opacity: 0.7; font: Kirigami.Theme.smallFont
                    }
                }
            }
            Item { Layout.preferredWidth: page.sumWidth; Layout.minimumWidth: page.sumWidth; Layout.maximumWidth: page.sumWidth }
        }
        Kirigami.Separator { Layout.fillWidth: true }

        ListView {
            id: list
            objectName: "timelineList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: page.timeline.lanes
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            // Nothing moves under the pointer: what arrives meanwhile is shown when it leaves.
            HoverHandler { onHoveredChanged: page.timeline.hold(hovered) }
            delegate: Item {
                id: lane
                required property var row
                required property string key
                objectName: "lane_" + key
                width: list.width
                height: Kirigami.Units.gridUnit * 3.4
                RowLayout {
                    anchors.fill: parent
                    spacing: Kirigami.Units.largeSpacing
                    ColumnLayout {
                        Layout.preferredWidth: page.nameWidth
                        Layout.minimumWidth: page.nameWidth
                        Layout.maximumWidth: page.nameWidth
                        spacing: 0
                        opacity: lane.row.removed ? 0.55 : 1
                        QQC2.Label { objectName: "laneName"; Layout.fillWidth: true; textFormat: Text.PlainText; elide: Text.ElideRight; font.bold: true; text: lane.row.name }
                        QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; elide: Text.ElideRight; opacity: 0.7; font: Kirigami.Theme.smallFont; text: lane.row.under }
                    }
                    Item {
                        id: bar
                        objectName: "laneBar"
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        opacity: lane.row.removed ? 0.55 : 1
                        Repeater {
                            model: lane.row.pieces
                            Rectangle {
                                id: piece
                                required property var modelData
                                objectName: "piece_" + modelData.kind
                                // What asks something of the owner stands above the rest, however short it was.
                                readonly property bool asks: modelData.kind === "waited"
                                x: modelData.x * bar.width; width: Math.max(1, modelData.width * bar.width)
                                y: bar.height * (asks ? 0.14 : 0.24); height: bar.height * (asks ? 0.56 : 0.36)
                                z: asks ? 1 : 0
                                color: page.ink(modelData.kind)
                                HoverHandler { id: pieceOver }
                                Tip { visible: pieceOver.hovered; text: piece.modelData.tip }
                                TapHandler { onTapped: page.timeline.pick(lane.key, piece.modelData.index) }
                            }
                        }
                        Repeater {
                            model: page.timeline.axis.gaps || []
                            Hatch { required property var modelData; objectName: "gap"; x: modelData.x * bar.width; width: modelData.width * bar.width; y: bar.height * 0.24; height: bar.height * 0.36 }
                        }
                        Repeater {
                            model: lane.row.marks
                            Rectangle {
                                id: mark
                                required property var modelData
                                readonly property bool sub: modelData.kind === "subagent"
                                objectName: "mark_" + modelData.kind
                                x: modelData.x * bar.width - (sub ? 0 : width / 2)
                                width: sub ? Math.max(3, modelData.width * bar.width) : Kirigami.Units.gridUnit * 0.4
                                y: bar.height * (sub ? 0.76 : 0.02)
                                z: 2
                                height: sub ? 3 : width
                                rotation: sub ? 0 : 45
                                color: modelData.kind === "checks_failed" || modelData.kind === "circles" ? page.ink("failed") : Qt.alpha(Kirigami.Theme.textColor, 0.65)
                                HoverHandler { id: markOver; margin: 3 }
                                Tip { visible: markOver.hovered; text: mark.modelData.tip }
                            }
                        }
                    }
                    ColumnLayout {
                        Layout.preferredWidth: page.sumWidth
                        Layout.minimumWidth: page.sumWidth
                        Layout.maximumWidth: page.sumWidth
                        spacing: 0
                        QQC2.Label { objectName: "laneWaited"; textFormat: Text.PlainText; text: lane.row.waited; font.bold: lane.row.waitedAny; color: lane.row.waitedAny ? (page.dark ? "#FFA14D" : Brand.orangeText) : Kirigami.Theme.textColor; opacity: lane.row.waitedAny ? 1 : 0.6 }
                        QQC2.Label { objectName: "laneYours"; textFormat: Text.PlainText; text: lane.row.yours; opacity: 0.85; font: Kirigami.Theme.smallFont }
                        QQC2.Label { textFormat: Text.PlainText; text: lane.row.worked; opacity: 0.6; font: Kirigami.Theme.smallFont }
                    }
                }
            }
            QQC2.Label { anchors.centerIn: parent; visible: list.count === 0; opacity: 0.7; text: page.timeline.loaded ? "Nothing in this span." : "Reading\u2026" }
        }

        RowLayout {
            objectName: "timelinePicked"
            visible: page.timeline.picked.text !== undefined
            Layout.fillWidth: true
            QQC2.Label { Layout.fillWidth: true; textFormat: Text.PlainText; wrapMode: Text.Wrap; maximumLineCount: 4; elide: Text.ElideRight; text: page.timeline.picked.text !== undefined ? page.timeline.picked.title + " \u2014 " + page.timeline.picked.text : "" }
            QQC2.Button { objectName: "timelineOpen"; visible: page.timeline.picked.open === true; text: "Open the agent"; onClicked: page.timeline.open(page.timeline.picked.session) }
            QQC2.ToolButton { icon.name: "window-close"; Accessible.name: "Close"; onClicked: page.timeline.unpick() }
        }
        Repeater {
            model: page.timeline.notes.concat(page.timeline.since === "" ? [] : [page.timeline.since])
            QQC2.Label { required property string modelData; Layout.fillWidth: true; textFormat: Text.PlainText; wrapMode: Text.Wrap; opacity: 0.6; font: Kirigami.Theme.smallFont; text: modelData }
        }
    }
}
