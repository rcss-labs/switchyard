import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Switchyard.Native

/// Timeline: what every agent did, and above all when it waited for the owner and how long (docs/api.md, "Timeline").
Kirigami.Page {
    id: page
    objectName: "timelinePage"
    padding: 0
    readonly property var timeline: app.timeline
    readonly property bool dark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
    readonly property real nameWidth: Math.min(Kirigami.Units.gridUnit * 12, width * 0.24)
    // The sums are never cut: the names and the axis give way.
    readonly property real sumWidth: Math.min(Kirigami.Units.gridUnit * 14, Math.max(Math.ceil(widest.advanceWidth) + Kirigami.Units.smallSpacing, width * 0.22))
    readonly property real barSpace: scrolls.width
    FontMetrics { id: bold; font.bold: true }
    TextMetrics { id: widest; font: bold.font; text: "waited for you 23 h 59 min" }
    readonly property var axis: timeline.axis
    readonly property var colors: ({waited: ink("waited"), your_turn: ink("your_turn"), worked: ink("worked"), review: ink("review"), limit: ink("limit"),
                                    failed: ink("failed"), ended: ink("ended"), other: ink("other"), mark: Qt.alpha(Kirigami.Theme.textColor, 0.65),
                                    bad: ink("failed"), hatch: Qt.alpha(Kirigami.Theme.textColor, 0.35)})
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
            QQC2.CheckBox { objectName: "onlyWaited"; text: "Only agents that waited for you"; checked: page.timeline.onlyWaited; onToggled: page.timeline.onlyWaited = checked }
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
                LaneStrip {
                    objectName: "atOnceStrip"
                    anchors.fill: parent
                    atOnce: page.axis.atOnce || []
                    most: page.axis.most || 1
                    colors: page.colors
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
            Item { Layout.preferredWidth: page.sumWidth + page.barSpace; Layout.minimumWidth: page.sumWidth + page.barSpace; Layout.maximumWidth: page.sumWidth + page.barSpace }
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
            Item { Layout.preferredWidth: page.sumWidth + page.barSpace; Layout.minimumWidth: page.sumWidth + page.barSpace; Layout.maximumWidth: page.sumWidth + page.barSpace }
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
            readonly property alias hoverText: tip.text
            QQC2.ScrollBar.vertical: QQC2.ScrollBar { id: scrolls }
            // Nothing moves under a pointer that moves: what arrives meanwhile is shown when it leaves or rests.
            // One handler and one tooltip for all lanes; the piece is found from where the pointer is.
            HoverHandler {
                id: over
                onPointChanged: if (hovered) { page.timeline.hold(true); list.tell() }
                onHoveredChanged: { page.timeline.hold(hovered); list.tell() }
            }
            TapHandler {
                onTapped: (point) => {
                    const hit = list.under(list.mapFromItem(parent, point.position.x, point.position.y))
                    if (hit && hit.index >= 0) page.timeline.pick(hit.session, hit.index)
                }
            }
            function under(at) {
                const lane = list.itemAtIndex(list.indexAt(at.x, list.contentY + at.y))
                if (!lane) return null
                const p = lane.bar.mapFromItem(list, at.x, at.y)
                if (p.x < 0 || p.x > lane.bar.width) return null
                const hit = page.timeline.at(lane.key, p.x / lane.bar.width, p.y / lane.bar.height, 1 / lane.bar.width)
                return { session: lane.key, index: hit.index, tip: hit.tip }
            }
            function pointer() { return list.mapFromItem(over.parent, over.point.position.x, over.point.position.y) }
            function tell() {
                const hit = over.hovered ? under(pointer()) : null
                tip.text = hit ? hit.tip : ""
            }
            onContentYChanged: tell()
            Tip {
                id: tip
                parent: list
                visible: text !== ""
                readonly property point at: text !== "" ? list.pointer() : Qt.point(0, 0)
                x: Math.min(list.width - width, Math.max(0, at.x - width / 2))
                y: at.y + Kirigami.Units.gridUnit * 1.5
            }
            delegate: Item {
                id: lane
                required property var row
                required property string key
                objectName: "lane_" + key
                property alias bar: laneStrip
                width: list.width - page.barSpace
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
                    LaneStrip {
                        id: laneStrip
                        objectName: "laneBar"
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        opacity: lane.row.removed ? 0.55 : 1
                        pieces: lane.row.pieces
                        marks: lane.row.marks
                        from: page.axis.from || 0
                        to: page.axis.to || 0
                        gaps: page.axis.gaps || []
                        colors: page.colors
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
