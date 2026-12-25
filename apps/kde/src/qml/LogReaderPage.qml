import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami

/// The reader for big logs (docs/api.md, "Logs"). It draws only the lines on screen: a list of ten million rows would
/// pass what the scene can place (positions are floats), so the scroll bar here counts lines, not pixels.
Rectangle {
    id: page
    objectName: "logPage"
    color: Look.page
    readonly property var reader: app.logReader
    readonly property var file: reader.file
    readonly property bool opened: file.path !== undefined
    readonly property font mono: Kirigami.Theme.fixedWidthFont
    property string unfolded: ""
    // A line too tall for the view is shown whole in a pane of its own.
    property string pane: ""
    function unfold(key, text) {
        const columns = Math.max(20, (view.width - Look.size(252)) / metrics.averageCharacterWidth)
        const rows = text.split("\n").reduce((n, part) => n + Math.max(1, Math.ceil(part.length / columns)), 0)
        const tall = rows > view.screen * 0.7
        pane = tall ? text : ""
        unfolded = tall ? "" : key
    }
    function fold() { pane = ""; unfolded = "" }
    Accessible.name: "Logs"

    function levelInk(level) {
        if (level === "error") return Look.toneInk("bad")
        if (level === "warning") return Look.toneInk("attention")
        return Look.ink
    }
    // The controls say what filters the log that is shown.
    function syncControls() {
        words.text = reader.words
        pattern.checked = reader.pattern
        for (let i = 0; i < toggles.count; ++i) toggles.itemAt(i).checked = reader.levels.includes(toggles.itemAt(i).modelData)
    }
    Component.onCompleted: syncControls()
    Connections { target: page.reader; function onControlsChanged() { page.syncControls(); page.fold() }
        function onForgot() { page.fold() } }
    function levels() { return ["error", "warning", "info", "debug", "other"].filter((l, i) => toggles.itemAt(i).checked) }
    function search() { reader.filter(words.text, pattern.checked, levels()) }
    function openTyped() { reader.open(path.text, at.currentIndex > 0 ? at.currentText : "") }
    component Plain: Words {}

    DropArea {
        anchors.fill: parent
        onDropped: (drop) => { if (drop.hasUrls) page.reader.open(app.localPath(drop.urls[0]), "") }
    }

    FileDialog {
        id: chooser
        objectName: "logChooser"
        title: "Open a log"
        onAccepted: page.reader.open(app.localPath(selectedFile), "")
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            objectName: "logHeader"
            title: "Logs"
            sub: "Read a log, however big it is"
            ActionButton { objectName: "logClose"; visible: page.opened; text: "Close log"; icon.name: "window-close"; onClicked: page.reader.close() }
        }
        Item {
            Layout.fillWidth: true
            implicitHeight: Look.control + Look.m * 2
            RowLayout {
                anchors { fill: parent; leftMargin: Look.xl; rightMargin: Look.xl }
                spacing: Look.s
                EntryField { id: path; objectName: "logPath"; mono: true; Layout.fillWidth: true; placeholderText: "Path of a log, or drop a file here"; Accessible.name: "Path of a log"; onAccepted: page.openTyped() }
                Dropdown { id: at; objectName: "logHost"; Accessible.name: "Computer"; implicitWidth: 160; visible: count > 1; model: ["This computer"].concat(app.hostNames.filter((h) => h !== "local")) }
                // A file dialog shows the files of this computer only.
                ActionButton { objectName: "logChoose"; visible: at.currentIndex <= 0; text: "Choose\u2026"; icon.name: "document-open"; onClicked: chooser.open() }
                ActionButton { objectName: "logOpen"; kind: "primary"; text: "Open"; onClicked: page.openTyped() }
            }
            Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }
        }

    ColumnLayout {
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.margins: Look.xl
        Layout.topMargin: Look.l
        spacing: Look.s
        Plain { objectName: "logProblem"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; color: page.levelInk("error"); text: page.reader.problem }
        EmptyNote { visible: !page.opened; Layout.fillWidth: true; Layout.topMargin: Look.xl * 2; iconName: "text-x-log"; title: "No log is open"; text: "Open a log to read it, however big it is." }

        // Several logs at once, as tabs.
        Flow {
            visible: page.reader.tabs.length > 1
            Layout.fillWidth: true
            spacing: Look.s
            Repeater {
                model: page.reader.tabs
                T.AbstractButton {
                    required property var modelData
                    required property int index
                    objectName: "logTab_" + index
                    id: tab
                    hoverEnabled: true
                    implicitHeight: Look.control
                    leftPadding: Look.m; rightPadding: Look.m
                    implicitWidth: implicitContentWidth + leftPadding + rightPadding
                    contentItem: Plain { text: tab.modelData.name; font.weight: tab.modelData.current ? Font.DemiBold : Font.Normal; elide: Text.ElideMiddle; verticalAlignment: Text.AlignVCenter }
                    background: Rectangle { radius: Look.radius; color: tab.modelData.current ? Look.pick : tab.hovered ? Look.hover : "transparent"; border.width: tab.visualFocus ? 2 : 0; border.color: Look.focus }
                    width: Math.min(implicitWidth, Look.size(252))
                    Accessible.name: modelData.name
                    onClicked: page.reader.showTab(index)
                }
            }
        }

        ColumnLayout {
            visible: page.opened
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Look.s
            RowLayout {
                spacing: Look.m
                Plain { objectName: "logName"; Layout.fillWidth: true; Layout.preferredWidth: 0; elide: Text.ElideMiddle; font.weight: Font.DemiBold; text: page.opened ? (page.file.host ? page.file.host + ": " : "") + page.file.path : "" }
                Plain { objectName: "logRead"; quiet: true; text: page.opened ? page.file.read : "" }
                ToggleOption { objectName: "logFollow"; text: "Follow"; checked: page.reader.follow; onToggled: page.reader.follow = checked }
            }
            Repeater {
                model: page.opened ? page.file.notes : []
                Plain { required property string modelData; Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; text: modelData }
            }

            // Lines over time; errors and warnings in their own colours. A click jumps, a drag keeps that time.
            Item {
                id: histogram
                objectName: "logHistogram"
                Layout.fillWidth: true
                Layout.preferredHeight: Look.size(54)
                readonly property var bars: page.reader.bars
                readonly property real slot: bars.length ? width / bars.length : width
                Repeater {
                    model: histogram.bars
                    Item {
                        id: slice
                        required property var modelData
                        required property int index
                        x: index * histogram.slot; width: histogram.slot; height: histogram.height
                        Rectangle { anchors.bottom: parent.bottom; width: Math.max(1, parent.width - 1); height: parent.height * slice.modelData.total; color: Qt.alpha(Look.ink, 0.25) }
                        Rectangle { id: errors; anchors.bottom: parent.bottom; width: Math.max(1, parent.width - 1); height: slice.modelData.errors > 0 ? Math.max(2, slice.height * slice.modelData.errors) : 0; color: page.levelInk("error") }
                        Rectangle { anchors.bottom: errors.top; width: Math.max(1, parent.width - 1); height: slice.modelData.warnings > 0 ? Math.max(2, slice.height * slice.modelData.warnings) : 0; color: page.levelInk("warning") }
                    }
                }
                Rectangle { visible: drag.pressed; height: parent.height; x: Math.min(drag.from, drag.mouseX); width: Math.abs(drag.mouseX - drag.from); color: Qt.alpha(Look.focus, 0.3) }
                MouseArea {
                    id: drag
                    property real from: 0
                    anchors.fill: parent
                    hoverEnabled: true
                    onPressed: (mouse) => from = mouse.x
                    onReleased: (mouse) => {
                        const a = Math.floor(from / histogram.slot), b = Math.floor(mouse.x / histogram.slot)
                        if (Math.abs(mouse.x - from) > 5) page.reader.keepSpan(a, b); else page.reader.goToBar(a)
                    }
                    QQC2.ToolTip.visible: containsMouse && histogram.bars.length > 0
                    QQC2.ToolTip.text: { const b = histogram.bars[Math.floor(mouseX / histogram.slot)]; return b ? b.tip : "" }
                }
            }

            RowLayout {
                spacing: Look.s
                EntryField { id: words; objectName: "logWords"; iconName: "search"; Layout.fillWidth: true; placeholderText: pattern.checked ? "Pattern" : "Words"; Accessible.name: placeholderText; onAccepted: page.search() }
                ToggleOption { id: pattern; objectName: "logPattern"; text: "pattern" }
                ActionButton { objectName: "logSearch"; text: "Filter"; onClicked: page.search() }
                EntryField { id: jump; objectName: "logJump"; Layout.preferredWidth: Look.size(180); implicitWidth: Look.size(180); placeholderText: "Go to 14:02 or a line"; Accessible.name: placeholderText; onAccepted: color = page.reader.goToTime(text) ? Look.ink : page.levelInk("error") }
            }
            Flow {
                Layout.fillWidth: true
                spacing: Look.l
                Repeater {
                    id: toggles
                    model: ["error", "warning", "info", "debug", "other"]
                    ToggleOption { required property string modelData; objectName: "level_" + modelData; text: modelData; onToggled: page.search() }
                }
                ActionButton { text: "All times"; kind: "ghost"; onClicked: page.reader.clearSpan() }
                ActionButton { objectName: "logClear"; visible: page.reader.filtered; text: "Clear"; kind: "ghost"; onClicked: page.reader.clearFilter() }
                Plain { objectName: "logMatches"; visible: text !== ""; height: Look.control; verticalAlignment: Text.AlignVCenter; text: page.reader.matches }
            }

            FontMetrics { id: metrics; font: page.mono }
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                color: Look.card
                radius: Look.radius
                border.color: view.activeFocus ? Look.focus : Look.line
            RowLayout {
                anchors.fill: parent
                anchors.margins: Look.xs
                spacing: 0
                Item {
                    id: view
                    objectName: "logView"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    activeFocusOnTab: true
                    Accessible.role: Accessible.List
                    Accessible.name: "Lines of the log"
                    readonly property real lineHeight: Math.ceil(metrics.height) + 2
                    readonly property int screen: Math.max(1, Math.floor(height / lineHeight))
                    onScreenChanged: page.reader.setVisibleLines(screen)
                    Component.onCompleted: page.reader.setVisibleLines(screen)
                    WheelHandler { onWheel: (event) => page.reader.scrollBy(-event.angleDelta.y / 40) }
                    Keys.onUpPressed: page.reader.scrollBy(-1)
                    Keys.onDownPressed: page.reader.scrollBy(1)
                    Keys.onPressed: (event) => {
                        if (event.key === Qt.Key_PageUp) page.reader.scrollBy(1 - screen)
                        else if (event.key === Qt.Key_PageDown) page.reader.scrollBy(screen - 1)
                        else if (event.key === Qt.Key_Home) page.reader.scrollTo(1)
                        else if (event.key === Qt.Key_End) page.reader.scrollTo(page.reader.total)
                        else if (event.matches(StandardKey.Copy)) page.reader.copySelected()
                        else return
                        event.accepted = true
                    }
                    Column {
                        width: view.width
                        Repeater {
                            model: page.reader.lines
                            Rectangle {
                                id: line
                                required property var row
                                required property string key
                                readonly property bool open: page.unfolded === line.key
                                objectName: "logLine"
                                readonly property bool selected: row.at >= page.reader.selectedFrom && row.at <= page.reader.selectedTo
                                width: view.width
                                height: (open ? Math.max(view.lineHeight, lineText.height) : view.lineHeight) + (fieldsText.visible ? fieldsText.implicitHeight : 0)
                                color: selected ? Qt.alpha(Look.focus, 0.3) : "transparent"
                                MouseArea {
                                    anchors.fill: parent
                                    onClicked: (mouse) => {
                                        view.forceActiveFocus()
                                        page.reader.select(line.row.at, mouse.modifiers & Qt.ShiftModifier)
                                        // A click unfolds any line, wrapped; a click with Shift only selects.
                                        if (mouse.modifiers & Qt.ShiftModifier) return
                                        if (line.open) page.fold(); else page.unfold(line.key, line.row.all !== "" ? line.row.all : line.row.text)
                                    }
                                }
                                Row {
                                    id: cells
                                    height: view.lineHeight
                                    spacing: Look.m
                                    Plain { width: Look.size(99); horizontalAlignment: Text.AlignRight; quiet: true; elide: Text.ElideNone; font: page.mono; text: line.row.number }
                                    Plain { width: Look.size(72); quiet: true; font: page.mono; text: line.row.time }
                                    Plain { width: Look.size(63); font: page.mono; color: page.levelInk(line.row.level); text: line.row.level === "other" ? "" : line.row.level }
                                    Plain { visible: text !== ""; font: page.mono; quiet: true; text: line.row.cut }
                                    Plain {
                                        id: lineText
                                        objectName: "logText"
                                        width: line.open ? Math.max(Look.size(180), view.width - x) : implicitWidth
                                        wrapMode: line.open ? Text.WrapAtWordBoundaryOrAnywhere : Text.NoWrap
                                        elide: Text.ElideNone
                                        leftPadding: line.row.more ? Look.size(36) : 0
                                        font: page.mono
                                        color: page.levelInk(line.row.level)
                                        text: line.open && line.row.all !== "" ? line.row.all : line.row.text
                                    }
                                }
                                Plain { id: fieldsText; visible: line.open && line.row.fields !== ""; y: line.height - implicitHeight; x: Look.size(252); font: page.mono; quiet: true; text: line.row.fields }
                            }
                        }
                    }
                }
                QQC2.ScrollBar {
                    objectName: "logBar"
                    Layout.fillHeight: true
                    orientation: Qt.Vertical
                    policy: QQC2.ScrollBar.AlwaysOn
                    size: page.reader.total > 0 ? Math.max(0.03, Math.min(1, view.screen / page.reader.total)) : 1
                    position: page.reader.total > view.screen ? (page.reader.first - 1) / (page.reader.total - view.screen) * (1 - size) : 0
                    onPositionChanged: if (pressed && size < 1) page.reader.scrollTo(1 + position / (1 - size) * (page.reader.total - view.screen))
                }
            }
            }

            RowLayout {
                objectName: "logPane"
                visible: page.pane !== ""
                Layout.fillWidth: true
                Layout.preferredHeight: page.height * 0.35
                Layout.maximumHeight: page.height * 0.35
                QQC2.ScrollView {
                    id: paneScroll
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    QQC2.TextArea {
                        objectName: "logPaneText"
                        textFormat: TextEdit.PlainText
                        readOnly: true
                        selectByMouse: true
                        wrapMode: TextEdit.WrapAnywhere
                        font: page.mono
                        text: page.pane
                    }
                }
                ActionButton { objectName: "logPaneClose"; Layout.alignment: Qt.AlignTop; kind: "ghost"; icon.name: "window-close"; tip: "Close the line"; onClicked: page.fold() }
            }

            RowLayout {
                Plain { objectName: "logSaid"; Layout.fillWidth: true; wrapMode: Text.Wrap; quiet: true; text: page.reader.said }
                ActionButton { objectName: "logCopy"; text: "Copy"; enabled: page.reader.selectedFrom > 0; onClicked: page.reader.copySelected() }
                ActionButton { objectName: "logGive"; text: "Give the selection\u2026"; enabled: page.reader.selectedFrom > 0; onClicked: picker.ask((session) => page.reader.give(session, false)) }
                ActionButton { objectName: "logGiveAll"; visible: page.reader.filtered; text: "Give all matches (" + page.reader.matchedSize + ")\u2026"; onClicked: picker.ask((session) => page.reader.give(session, true)) }
            }
        }
        Item { Layout.fillHeight: true; visible: !page.opened }
    }
    }
    AgentPicker { id: picker }
}
