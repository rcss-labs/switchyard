import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Jump anywhere (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 5): a field over everything for
/// agents, Inbox items, actions and settings pages.
QQC2.Popup {
    id: jump
    signal chosen(var entry)
    property var results: []
    property bool took: false
    readonly property var settingsPages: [
        { id: "general", label: "General" }, { id: "sources", label: "Sources" }, { id: "agents", label: "Agents" },
        { id: "credentials", label: "Credentials" }, { id: "hosts", label: "Hosts" }, { id: "finish", label: "Finish defaults" }, { id: "templates", label: "Templates" },
        { id: "obsidian", label: "Obsidian export" }].concat(app.copies.supported ? [{ id: "disk", label: "Disk" }] : [])
            .concat(app.telemetry.supported ? [{ id: "telemetry", label: "Telemetry" }] : [])
            .concat(app.connections.supported ? [{ id: "connections", label: "Connections" }] : [])

    function update() {
        results = app.jump(field.text, settingsPages)
        // "New agent" is what Return does only when nothing else matches.
        const first = results.findIndex(entry => entry.kind !== "new")
        list.currentIndex = results.length === 0 ? -1 : Math.max(0, first)
    }
    function run(index) {
        if (index < 0 || index >= results.length) return
        const entry = results[index]
        // What leaves the screen as it is gives the keyboard back to where it was.
        took = !(["yes", "refresh", "update"].includes(entry.kind) || (entry.kind === "agent" && entry.id === app.selectedAgentId))
        close()
        // After the field is gone, so that what opens can have the keyboard.
        Qt.callLater(() => jump.chosen(entry))
    }

    parent: QQC2.Overlay.overlay
    modal: true
    focus: true
    closePolicy: QQC2.Popup.CloseOnEscape | QQC2.Popup.CloseOnPressOutside
    width: Math.min(Kirigami.Units.gridUnit * 34, parent.width - Kirigami.Units.gridUnit * 4)
    x: Math.round((parent.width - width) / 2)
    y: Math.round(parent.height * 0.14)
    padding: Kirigami.Units.smallSpacing
    onAboutToShow: { took = false; field.text = ""; update() }
    // The terminal widget lies above the QML scene: it hides, as for a dialog.
    property bool counted: false
    function uncount() { if (counted) { counted = false; Brand.overlayCount = Math.max(0, Brand.overlayCount - 1) } }
    onOpened: { if (!counted) { counted = true; Brand.overlayCount++ } field.forceActiveFocus() }
    onClosed: { uncount(); app.jumpClosed(!took) }
    Component.onDestruction: uncount()

    contentItem: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing
        Kirigami.SearchField {
            id: field
            objectName: "jumpText"
            Layout.fillWidth: true
            placeholderText: "Jump to an agent, a ticket, an action\u2026"
            focusSequence: ""
            autoAccept: false
            onTextChanged: jump.update()
            Keys.onDownPressed: list.incrementCurrentIndex()
            Keys.onUpPressed: list.decrementCurrentIndex()
            Keys.onReturnPressed: (event) => { if (!event.isAutoRepeat) jump.run(list.currentIndex) }
            Keys.onEnterPressed: (event) => { if (!event.isAutoRepeat) jump.run(list.currentIndex) }
            Keys.onEscapePressed: jump.close()
        }
        ListView {
            id: list
            objectName: "jumpList"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(contentHeight, jump.parent.height * 0.62)
            clip: true
            model: jump.results
            highlightMoveDuration: 0
            boundsBehavior: Flickable.StopAtBounds
            delegate: Column {
                id: entry
                required property var modelData
                required property int index
                readonly property bool current: ListView.isCurrentItem
                width: ListView.view.width
                // Not ListView.section, which does not read a property of an entry of a plain array.
                QQC2.Label {
                    objectName: "jumpGroup_" + entry.modelData.group
                    visible: entry.index === 0 || jump.results[entry.index - 1].group !== entry.modelData.group
                    leftPadding: Kirigami.Units.smallSpacing * 2
                    topPadding: Kirigami.Units.smallSpacing
                    text: entry.modelData.group
                    opacity: 0.6
                    font: { const f = Kirigami.Theme.smallFont; f.bold = true; return f }
                }
                QQC2.ItemDelegate {
                id: row
                readonly property var modelData: entry.modelData
                readonly property bool current: entry.current
                objectName: "jump_" + modelData.kind + "_" + modelData.id
                width: entry.width
                highlighted: current
                onClicked: jump.run(entry.index)
                Accessible.name: modelData.title
                background: Rectangle {
                    radius: Kirigami.Units.cornerRadius
                    color: row.current ? Brand.signalOrange : row.hovered ? Kirigami.Theme.alternateBackgroundColor : "transparent"
                }
                contentItem: ColumnLayout {
                    spacing: 0
                    RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        Rectangle {
                            visible: row.modelData.waiting && row.modelData.kind === "agent"
                            implicitWidth: Kirigami.Units.gridUnit * 0.45
                            implicitHeight: implicitWidth
                            radius: width / 2
                            color: row.current ? Brand.carbon : Brand.signalOrange
                        }
                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            text: row.modelData.title
                            color: row.current ? Brand.carbon : Kirigami.Theme.textColor
                        }
                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.maximumWidth: row.width * 0.45
                            elide: Text.ElideRight
                            text: row.modelData.note || row.modelData.shortcut
                            color: row.current ? Brand.carbon : Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                        }
                    }
                    // What a yes allows.
                    QQC2.Label {
                        visible: text !== ""
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        wrapMode: Text.WrapAnywhere
                        maximumLineCount: 4
                        elide: Text.ElideRight
                        text: row.modelData.detail
                        color: row.current ? Brand.carbon : Kirigami.Theme.disabledTextColor
                        font.family: "monospace"
                        font.pointSize: Kirigami.Theme.smallFont.pointSize
                    }
                }
                }
            }
        }
    }
}
