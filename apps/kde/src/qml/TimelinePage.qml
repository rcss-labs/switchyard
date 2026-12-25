import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Switchyard.Native

/// Timeline: what every agent did, and above all when it waited for the owner and how long (docs/api.md, "Timeline").
Rectangle {
    id: page
    objectName: "timelinePage"
    color: Look.page
    readonly property var timeline: app.timeline
    readonly property bool dark: Look.dark
    readonly property real barSpace: Look.m // the room of the scroll bar
    readonly property var axis: timeline.axis
    readonly property var colors: ({waited: ink("waited"), your_turn: ink("your_turn"), worked: ink("worked"), review: ink("review"), limit: ink("limit"),
                                    failed: ink("failed"), ended: ink("ended"), other: ink("other"), mark: Look.quiet, number: Look.card,
                                    bad: ink("failed"), hatch: Qt.alpha(Look.ink, 0.35), card: Look.card, fold: Qt.alpha(Look.ink, 0.07)})
    // Before the first layout the width says nothing: a reading for it would join everything.
    readonly property real axisWidth: strip.width
    onAxisWidthChanged: measure()
    Component.onCompleted: measure()
    function measure() { if (axisWidth >= 100) timeline.setWidth(Math.round(axisWidth), Look.scale) }
    Accessible.name: "Timeline"

    // Waiting for the owner is what one look should find: the only strong colour.
    function ink(kind) {
        if (kind === "waited") return Brand.signalOrange
        if (kind === "your_turn") return Brand.teal // "Finished, your turn", as in the sidebar
        if (kind === "worked") return page.dark ? "#6B8E4E" : "#8DB36B" // clearly not that teal
        if (kind === "review") return Qt.alpha(page.dark ? "#8FC0F5" : "#1F5A96", 0.55)
        if (kind === "limit") return page.dark ? "#C084FC" : "#7E22CE"
        if (kind === "failed") return page.dark ? "#FF8F85" : "#B3261E"
        return Qt.alpha(Look.ink, kind === "ended" ? 0.12 : 0.3)
    }
    component Tip: QQC2.ToolTip {
        id: tip
        contentItem: QQC2.Label { textFormat: Text.PlainText; text: tip.text; wrapMode: Text.Wrap }
    }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        PageHeader {
            objectName: "timelineHeader"
            title: "Timeline"
            sub: "What each agent did, and when it waited"
            Segments {
                prefix: "span_"
                Accessible.name: "Time shown"
                options: [{ id: "6h", label: "6 hours" }, { id: "24h", label: "24 hours" }, { id: "7d", label: "7 days" }, { id: "30d", label: "30 days" }]
                current: page.timeline.span
                onPicked: (id) => page.timeline.span = id
            }
        }
        FilterBar {
            Repeater {
                model: [["waited", "waited for you"], ["your_turn", "your turn"], ["worked", "worked"], ["review", "in review"], ["limit", "limit"], ["failed", "failed"], ["ended", "ended"]]
                Row {
                    id: legend
                    required property var modelData
                    height: Look.control
                    rightPadding: Look.s
                    spacing: Look.xs
                    Rectangle { width: Look.size(12); height: width; radius: 3; color: page.ink(legend.modelData[0]); anchors.verticalCenter: parent.verticalCenter }
                    Words { text: legend.modelData[1]; quiet: true; small: true; anchors.verticalCenter: parent.verticalCenter }
                }
            }
            ToggleOption { objectName: "onlyWaited"; text: "Only agents that waited for you"; checked: page.timeline.onlyWaited; onToggled: page.timeline.onlyWaited = checked }
        }

    // The sentence, then the lanes in a card: they use the width.
    ColumnLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.margins: Look.xl
        spacing: Look.m

        Words { objectName: "timelineSentence"; Layout.fillWidth: true;
            HoverHandler { id: sentenceOver }
            Tip { visible: sentenceOver.hovered && page.timeline.sentenceTip !== ""; text: page.timeline.sentenceTip }
            wrapMode: Text.Wrap; font.pixelSize: Look.size(17); font.weight: Font.DemiBold; text: page.timeline.sentence }
        Words { Layout.fillWidth: true; visible: text !== ""; wrapMode: Text.Wrap; color: Look.toneInk("bad"); text: page.timeline.problem }

        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            color: Look.card; radius: Look.cardRadius; border.color: Look.line
        ColumnLayout {
        anchors.fill: parent
        anchors.margins: Look.l
        spacing: Look.s

        // Above the lanes: how many worked and how many waited at each moment. A drag over it keeps that span.
        // It, the times and every lane have the same width, which is all there is.
        Words { objectName: "atOnceWords"; quiet: true; small: true; text: "At once, up to " + (page.axis.most || 1) }
        Item {
            id: strip
            objectName: "timelineStrip"
            Layout.fillWidth: true
            Layout.rightMargin: page.barSpace
            Layout.preferredHeight: Look.size(36)
            LaneStrip {
                objectName: "atOnceStrip"
                anchors.fill: parent
                atOnce: page.axis.atOnce || []
                axis: page.axis.time
                most: page.axis.most || 1
                colors: page.colors
            }
            Rectangle { visible: drag.pressed; height: parent.height; x: Math.min(drag.from, drag.mouseX); width: Math.abs(drag.mouseX - drag.from); color: Qt.alpha(Look.focus, 0.3) }
            MouseArea {
                id: drag
                property real from: 0
                anchors.fill: parent
                onPressed: (mouse) => from = mouse.x
                onReleased: (mouse) => { if (Math.abs(mouse.x - from) > 5) page.timeline.zoom(from / width, mouse.x / width) }
            }
        }
        Item {
            id: tickLine
            objectName: "timelineScale"
            Layout.fillWidth: true
            Layout.rightMargin: page.barSpace
            Layout.preferredHeight: Look.size(18)
            Repeater {
                model: page.axis.ticks || []
                Words {
                    id: tick
                    objectName: "tick"
                    required property var modelData
                    x: Math.max(0, Math.min(tickLine.width - width, modelData.x * tickLine.width - width / 2))
                    text: modelData.text; quiet: true; small: true; elide: Text.ElideNone
                    HoverHandler { id: tickOver }
                    Tip { visible: tickOver.hovered && text !== ""; text: tick.modelData.tip }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }

        ListView {
            id: list
            objectName: "timelineList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: page.timeline.lanes
            boundsBehavior: Flickable.StopAtBounds
            readonly property alias hoverText: tip.text
            QQC2.ScrollBar.vertical: ThinBar {}
            // At the end of the lanes: in a small window they need the room.
            footer: Words {
                objectName: "timelineNotes"
                width: list.width - page.barSpace
                topPadding: Look.s
                visible: text !== ""
                wrapMode: Text.Wrap; quiet: true; small: true
                readonly property var lines: page.timeline.notes.concat(page.timeline.since === "" ? [] : [page.timeline.since])
                text: lines.slice(0, 1).concat(lines.slice(1).join(" ")).filter(l => l !== "").join("\n")
            }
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
                y: at.y + Look.size(27)
            }
            delegate: Item {
                id: lane
                required property var row
                required property string key
                objectName: "lane_" + key
                property alias bar: laneStrip
                width: list.width - page.barSpace
                height: Look.size(68)
                // The words stand above the bar, so that it has the whole width.
                ColumnLayout {
                    anchors.fill: parent
                    anchors.bottomMargin: Look.s
                    spacing: 0
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Look.m
                        Words {
                            objectName: "laneName"
                            Layout.fillWidth: true; Layout.maximumWidth: Math.ceil(implicitWidth); Layout.minimumWidth: Look.size(60)
                            font.weight: Font.DemiBold; text: lane.row.name
                            opacity: lane.row.removed ? 0.7 : 1
                        }
                        Words { Layout.fillWidth: true; Layout.preferredWidth: 0; quiet: true; small: true; text: lane.row.under }
                        ActionButton {
                            objectName: "laneFold"
                            visible: lane.row.folds
                            kind: "ghost"; implicitHeight: Look.size(22)
                            text: lane.row.open ? "Hide" : "Show"
                            onClicked: page.timeline.toggleShort()
                        }
                        Words { objectName: "laneWaited"; visible: lane.row.waitedAny; text: lane.row.waited; font.weight: Font.DemiBold; color: Look.toneInk("attention") }
                        Words { objectName: "laneYours"; visible: lane.row.yoursAny; text: lane.row.yours; small: true }
                        Words { visible: lane.row.workedAny; text: lane.row.worked; quiet: true; small: true }
                    }
                    LaneStrip {
                        id: laneStrip
                        objectName: "laneBar"
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        opacity: lane.row.removed ? 0.7 : 1
                        pieces: lane.row.pieces
                        marks: lane.row.marks
                        axis: page.axis.time
                        gaps: page.axis.gaps || []
                        colors: page.colors
                    }
                }
            }
            Words { anchors.centerIn: parent; visible: list.count === 0; quiet: true; text: page.timeline.loaded ? "Nothing in this span." : "Reading\u2026" }
        }

        RowLayout {
            objectName: "timelinePicked"
            visible: page.timeline.picked.text !== undefined
            Layout.fillWidth: true
            Words { Layout.fillWidth: true; wrapMode: Text.Wrap; maximumLineCount: 4; elide: Text.ElideRight; text: page.timeline.picked.text !== undefined ? page.timeline.picked.title + " \u2014 " + page.timeline.picked.text : "" }
            ActionButton { objectName: "timelineOpen"; visible: page.timeline.picked.open === true; text: "Open the agent"; onClicked: page.timeline.open(page.timeline.picked.session) }
            ActionButton { kind: "ghost"; icon.name: "window-close"; tip: "Close"; onClicked: page.timeline.unpick() }
        }
        }
        }
    }
    }
}
