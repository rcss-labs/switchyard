import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Switchyard.Native

/// Timeline: one bar for each agent, when it worked and when it waited for the owner (docs/api.md, "Timeline").
Rectangle {
    id: page
    objectName: "timelinePage"
    color: Look.page
    readonly property var timeline: app.timeline
    readonly property var axis: timeline.axis
    readonly property real nameWidth: Math.min(Look.size(236), width * 0.3)
    readonly property int rowHeight: Look.size(64)
    // Waiting for the owner is what one look should find: the only strong colour.
    readonly property var colors: Look.dark
        ? ({waited: Brand.signalOrange, worked: "#6B8E4E", your_turn: "#2B4A46", review: "#4B6480", limit: "#C084FC", failed: "#FF8F85", none: "#343431"})
        : ({waited: Brand.signalOrange, worked: "#8DB36B", your_turn: "#CFE9E4", review: "#A9C0DA", limit: "#7E22CE", failed: "#B3261E", none: "#EFEDE8"})
    readonly property color faint: Look.dark ? "#2A2A28" : "#F1EFEA"
    readonly property var names: ({worked: "worked", waited: "waited for you", your_turn: "finished, idle", failed: "failed", limit: "at a limit", review: "in review"})
    // Before the first layout the width says nothing: a reading for it would join everything.
    readonly property real axisWidth: ruler.width
    onAxisWidthChanged: measure()
    Component.onCompleted: measure()
    function measure() { if (axisWidth >= 100) timeline.setWidth(Math.round(axisWidth), Look.scale) }
    Accessible.name: "Timeline"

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
            sub: "When each agent worked, and when it waited for you"
            Segments {
                prefix: "span_"
                Accessible.name: "Time shown"
                options: [{ id: "6h", label: "6 hours" }, { id: "24h", label: "24 hours" }, { id: "7d", label: "7 days" }, { id: "30d", label: "30 days" }]
                current: page.timeline.span
                onPicked: (id) => page.timeline.span = id
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: Look.xl
            Layout.rightMargin: Look.xl + Look.m
            spacing: 0

            GridLayout {
                Layout.fillWidth: true
                columns: page.width < Look.size(820) ? 1 : 2
                rowSpacing: Look.m
                columnSpacing: Look.xl
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Look.xs
                    Words { objectName: "timelineSentence"; Layout.fillWidth: true; wrapMode: Text.Wrap; font.pixelSize: Look.size(20); font.weight: Font.DemiBold; text: page.timeline.sentence }
                    Words { objectName: "timelineLongest"; Layout.fillWidth: true; visible: text !== ""; quiet: true; text: page.timeline.longest }
                }
                Flow {
                    objectName: "timelineLegend"
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: parent.columns > 1 ? Look.xs : 0
                    Layout.fillWidth: parent.columns === 1
                    Layout.preferredWidth: visibleChildren.reduce((sum, c) => sum + (c.width > 0 ? c.width + spacing : 0), -spacing)
                    spacing: Look.l
                    Repeater {
                        model: page.axis.kinds || []
                        Row {
                            id: legend
                            objectName: "legend_" + modelData
                            required property string modelData
                            spacing: Look.size(6)
                            Rectangle { width: Look.size(12); height: width; radius: 3; color: page.colors[legend.modelData]; anchors.verticalCenter: parent.verticalCenter }
                            Words { text: page.names[legend.modelData]; quiet: true; font.pixelSize: Look.size(13); anchors.verticalCenter: parent.verticalCenter }
                        }
                    }
                }
            }
            Words { Layout.fillWidth: true; Layout.topMargin: Look.s; visible: text !== ""; wrapMode: Text.Wrap; color: Look.toneInk("bad"); text: page.timeline.problem }

            Item {
                id: board
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.topMargin: Look.l

                // Behind the rows: a faint line for each time, and one band for each long time in which nothing happened.
                Item {
                    id: grid
                    x: page.nameWidth
                    width: ruler.width
                    y: ruler.height
                    height: Math.min(list.height, Math.max(0, list.count * page.rowHeight - list.contentY))
                    Repeater {
                        model: (page.axis.ticks || []).filter(t => t.kind === "time")
                        Rectangle { required property var modelData; x: Math.round((modelData.line ?? modelData.x) * grid.width); width: 1; height: grid.height; color: page.faint }
                    }
                    Repeater {
                        model: page.axis.breaks || []
                        Rectangle { objectName: "breakBand"; required property var modelData; x: modelData.x * grid.width; width: modelData.width * grid.width; height: grid.height; color: Look.dark ? "#252523" : "#F6F4F0" }
                    }
                }

                // The axis. A drag over it keeps that span.
                Item {
                    id: ruler
                    objectName: "timelineScale"
                    x: page.nameWidth
                    width: parent.width - x
                    height: Look.size(30)
                    Repeater {
                        model: page.axis.ticks || []
                        Words {
                            objectName: "tick"
                            required property var modelData
                            x: Math.max(0, Math.min(ruler.width - width, modelData.x * ruler.width - width / 2))
                            y: Look.size(4)
                            text: modelData.text; quiet: true; small: true; elide: Text.ElideNone
                        }
                    }
                    Rectangle { visible: drag.pressed; height: parent.height + grid.height; radius: 3; x: Math.min(drag.from, drag.mouseX); width: Math.abs(drag.mouseX - drag.from); color: Qt.alpha(Look.focus, 0.2) }
                    MouseArea {
                        id: drag
                        objectName: "timelineDrag"
                        property real from: 0
                        readonly property var fold: (page.axis.breaks || []).find(b => mouseX >= b.x * width && mouseX <= (b.x + b.width) * width)
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.SplitHCursor
                        onPressed: (mouse) => { from = mouse.x; page.timeline.drag(true) }
                        onReleased: (mouse) => {
                            if (Math.abs(mouse.x - from) > 5) page.timeline.zoom(from / width, mouse.x / width)
                            page.timeline.drag(false)
                        }
                        onCanceled: page.timeline.drag(false)
                        Tip { visible: drag.containsMouse && !drag.pressed; text: drag.fold ? drag.fold.tip : "Drag across to look at that time only" }
                    }
                }

                ListView {
                    id: list
                    objectName: "timelineList"
                    anchors { fill: parent; topMargin: ruler.height }
                    clip: true
                    model: page.timeline.lanes
                    boundsBehavior: Flickable.StopAtBounds
                    activeFocusOnTab: true
                    keyNavigationEnabled: true
                    Accessible.role: Accessible.List
                    Accessible.name: "Agents"
                    readonly property alias hoverText: tip.text
                    Keys.onLeftPressed: if (currentItem) page.timeline.step(currentItem.key, -1)
                    Keys.onRightPressed: if (currentItem) page.timeline.step(currentItem.key, 1)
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
                            if (hit) page.timeline.pick(hit.session, hit.x)
                        }
                    }
                    /// The lane whose bar is there, and the place on its axis.
                    function under(at) {
                        const lane = list.itemAtIndex(list.indexAt(at.x, list.contentY + at.y))
                        if (!lane) return null
                        const p = lane.bar.mapFromItem(list, at.x, at.y)
                        if (p.x < 0 || p.x > lane.bar.width || p.y < 0 || p.y > lane.bar.height) return null
                        return { session: lane.key, x: p.x / lane.bar.width }
                    }
                    function pointer() { return list.mapFromItem(over.parent, over.point.position.x, over.point.position.y) }
                    /// Beside the bars only the band of a break has words.
                    function tell() {
                        const at = pointer(), hit = over.hovered ? under(at) : null
                        tip.text = hit ? page.timeline.at(hit.session, hit.x)
                                 : over.hovered && at.y < grid.height ? page.timeline.at("", (at.x - page.nameWidth) / ruler.width) : ""
                    }
                    // What was let go under a resting pointer has other words.
                    Connections { target: page.timeline; function onChanged() { Qt.callLater(list.tell) } }
                    onContentYChanged: tell()
                    Tip {
                        id: tip
                        parent: list
                        visible: text !== ""
                        readonly property point at: text !== "" ? list.pointer() : Qt.point(0, 0)
                        x: Math.min(list.width - width, Math.max(0, at.x - width / 2))
                        y: at.y + Look.size(27)
                    }
                    QQC2.ScrollBar.vertical: ThinBar { parent: board; x: board.width + 2; y: list.y; height: list.height }
                    delegate: Item {
                        id: lane
                        required property var row
                        required property string key
                        required property int index
                        objectName: "lane_" + key
                        property alias bar: laneBar
                        width: list.width
                        height: page.rowHeight
                        Accessible.role: Accessible.ListItem
                        Accessible.name: row.spoken
                        Rectangle { visible: lane.index > 0; width: parent.width; height: 1; color: page.faint }
                        Rectangle { visible: list.activeFocus && lane.ListView.isCurrentItem; anchors { fill: parent; topMargin: 3; bottomMargin: 2 } radius: Look.radius; color: "transparent"; border.color: Look.focus }
                        Column {
                            anchors.verticalCenter: parent.verticalCenter
                            x: list.activeFocus ? Look.xs : 0
                            width: page.nameWidth - Look.l
                            spacing: 2
                            Words {
                                id: name
                                objectName: "laneName"
                                width: parent.width; font.pixelSize: Look.size(15); font.weight: Font.DemiBold; quiet: lane.row.removed; text: lane.row.name
                                HoverHandler { id: nameOver }
                                Tip { visible: nameOver.hovered && text !== ""; text: (name.truncated ? [lane.row.name] : []).concat(lane.row.place === "" ? [] : [lane.row.place]).join("\n") }
                            }
                            Words { objectName: "laneLine"; width: parent.width; font.pixelSize: Look.size(13); quiet: !lane.row.waited; text: lane.row.line; Binding on color { when: lane.row.waited; value: Look.toneInk("attention") } }
                        }
                        LaneStrip {
                            id: laneBar
                            objectName: "laneBar"
                            x: page.nameWidth
                            width: parent.width - x
                            height: Look.size(24)
                            anchors.verticalCenter: parent.verticalCenter
                            opacity: lane.row.removed ? 0.6 : 1
                            pieces: lane.row.pieces
                            axis: page.axis.time
                            colors: page.colors
                        }
                    }
                    footer: Item {
                        width: list.width
                        height: under.height
                        Column {
                            id: under
                            width: parent.width
                            topPadding: Look.m
                            spacing: Look.s
                            Row {
                                visible: page.timeline.shortWords !== ""
                                spacing: Look.m
                                Words { objectName: "timelineShort"; anchors.verticalCenter: parent.verticalCenter; quiet: true; font.pixelSize: Look.size(13); text: page.timeline.shortWords }
                                ActionButton { objectName: "timelineShowShort"; kind: "ghost"; text: page.timeline.shortOpen ? "Hide" : "Show"; onClicked: page.timeline.toggleShort() }
                            }
                            Words { objectName: "timelineNote"; visible: text !== ""; width: parent.width; wrapMode: Text.Wrap; quiet: true; small: true; text: page.timeline.note }
                        }
                    }
                    Words { anchors.centerIn: parent; visible: list.count === 0 && page.timeline.shortWords === ""; quiet: true; text: page.timeline.loaded ? "No agent was there in this time." : page.timeline.problem === "" ? "Reading\u2026" : "" }
                }
            }

            RowLayout {
                objectName: "timelinePicked"
                visible: page.timeline.picked.text !== undefined
                Layout.fillWidth: true
                Layout.topMargin: Look.s
                spacing: Look.s
                Words { Layout.fillWidth: true; wrapMode: Text.Wrap; maximumLineCount: 7; elide: Text.ElideRight; text: page.timeline.picked.text !== undefined ? page.timeline.picked.title + "\n" + page.timeline.picked.text : "" }
                ActionButton { objectName: "timelineOpen"; visible: page.timeline.picked.open === true; text: "Open the agent"; onClicked: page.timeline.open(page.timeline.picked.session) }
                ActionButton { kind: "ghost"; icon.name: "window-close"; tip: "Close"; onClicked: page.timeline.unpick() }
            }
        }
    }
}
