import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// Under the agents: what two agents share, the limits, "Tools", Settings and Core's status. On a low window the part
/// above Settings scrolls, so that the agents keep their room.
ColumnLayout {
    id: foot
    property string section
    signal branchesRequested()
    signal skillsRequested()
    signal usageRequested()
    signal machineRequested()
    signal searchRequested()
    signal timelineRequested()
    signal logsRequested()
    signal settingsRequested()

    readonly property bool onPage: app.selectedAgentId === "" && app.shells.selected === ""
    /// The page shown is one of Tools: it opens for it, whatever was remembered.
    readonly property bool holdsPage: onPage && ["timeline", "branches", "search", "logs", "usage", "machine", "skills"].includes(section)
    property bool forced: holdsPage
    onHoldsPageChanged: forced = holdsPage
    readonly property bool open: app.toolsOpen || forced
    readonly property int warnings: app.extensionWarnings.length
    spacing: 2

    function toggle() {
        const next = !open
        forced = false
        app.toolsOpen = next
        scroll.reveal = next
    }

    Rectangle { Layout.fillWidth: true; Layout.bottomMargin: Look.xs; implicitHeight: 1; color: Look.line }

    Flickable {
        id: scroll
        objectName: "lowerPart"
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.preferredHeight: content.implicitHeight
        Layout.maximumHeight: content.implicitHeight
        Layout.minimumHeight: 0
        /// Opened on a low window the rows would be out of sight: "Tools" goes to the top, once they have their places.
        /// Closed, it is the row that must stay in view, below the notices, until the owner scrolls.
        property bool reveal: true
        function bringUp() { if (reveal) contentY = Math.max(0, Math.min(toolsRow.y, contentHeight - height)) }
        onContentHeightChanged: Qt.callLater(bringUp)
        onHeightChanged: Qt.callLater(bringUp)
        onMovementStarted: reveal = false
        contentWidth: width
        contentHeight: content.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        QQC2.ScrollBar.vertical: ThinBar {}

        ColumnLayout {
            id: content
            // The rows stay as wide as Settings below; the scroll bar takes the sidebar's margin.
            width: scroll.width
            spacing: 2

            // Two agents, one file: up to three here, all in the panel.
            ColumnLayout {
                id: fileNotices
                readonly property var loud: app.collisions.revision >= 0 ? app.collisions.cards.filter(card => !card.muted) : []
                Layout.fillWidth: true
                Layout.bottomMargin: Look.xs
                spacing: Look.xs
                visible: app.collisions.supported && app.collisions.cards.length > 0
                Repeater {
                    model: Math.min(3, fileNotices.loud.length)
                    T.ItemDelegate {
                        id: fileNotice
                        required property int index
                        readonly property var card: fileNotices.loud[index] || ({})
                        objectName: "collisionNotice_" + index
                        Layout.fillWidth: true
                        implicitHeight: words.implicitHeight + Look.m
                        hoverEnabled: true
                        Accessible.role: Accessible.Button
                        Accessible.name: "Two agents, one file: " + (card.path || "")
                        onClicked: app.collisions.panelOpen = true
                        contentItem: Item {
                            Column {
                                id: words
                                anchors { left: parent.left; right: parent.right; leftMargin: Look.m; rightMargin: Look.m; verticalCenter: parent.verticalCenter }
                                Words { width: parent.width; small: true; text: "Two agents, one file"; font.weight: Font.DemiBold }
                                Words { width: parent.width; small: true; quiet: true; elide: Text.ElideMiddle; text: fileNotice.card.path || "" }
                            }
                        }
                        background: Rectangle { radius: Look.radius; color: Look.toneWash("attention"); border.width: fileNotice.visualFocus ? 2 : 0; border.color: Look.focus }
                    }
                }
                ActionButton {
                    objectName: "collisionAll"
                    Layout.fillWidth: true
                    visible: fileNotices.loud.length > 3 || fileNotices.loud.length === 0
                    kind: "ghost"
                    text: fileNotices.loud.length > 3 ? (fileNotices.loud.length - 3) + " more\u2026" : "Files of two agents\u2026"
                    onClicked: app.collisions.panelOpen = true
                }
            }
            Words {
                objectName: "stepListsHint"
                visible: app.progress.supported && app.progress.offHint
                Layout.fillWidth: true
                Layout.margins: Look.s
                wrapMode: Text.Wrap
                small: true
                quiet: true
                text: "No agent keeps a step list. Turn it on in Settings."
            }
            T.ItemDelegate {
                id: limitsRow
                objectName: "limitsRow"
                readonly property string figures: app.limits.revision >= 0 ? app.limits.summary(app.limits.now) : ""
                Layout.fillWidth: true
                visible: app.limits.supported && figures !== ""
                implicitHeight: Look.control
                hoverEnabled: true
                Accessible.role: Accessible.Button
                Accessible.name: "Limits: " + figures
                onClicked: foot.usageRequested()
                contentItem: RowLayout {
                    spacing: Look.s
                    Words { Layout.leftMargin: 10; small: true; quiet: true; text: "Limits" }
                    Words { objectName: "limitsSummary"; Layout.fillWidth: true; Layout.rightMargin: 10; horizontalAlignment: Text.AlignRight; small: true; text: limitsRow.figures }
                }
                background: Rectangle { radius: Look.radius; color: limitsRow.hovered ? Look.hover : "transparent"; border.width: limitsRow.visualFocus ? 2 : 0; border.color: Look.focus }
            }

            NavRow {
                id: toolsRow
                objectName: "toolsRow"
                icon.name: foot.open ? "arrow-down" : "arrow-right"
                text: "Tools"
                // Closed, it says what a row inside it would.
                count: !foot.open && foot.warnings > 0 ? foot.warnings : ""
                loud: true
                Accessible.description: foot.open ? "Open" : "Closed"
                onClicked: foot.toggle()
            }
            NavRow {
                objectName: "timelineRow"
                visible: foot.open && app.timeline.supported
                icon.name: "view-calendar-timeline"
                text: "Timeline"
                on: foot.section === "timeline" && foot.onPage
                onClicked: foot.timelineRequested()
            }
            NavRow {
                objectName: "branchesRow"
                visible: foot.open && app.branches.supported
                icon.name: "vcs-branch"
                text: "Branches"
                on: foot.section === "branches" && foot.onPage
                onClicked: foot.branchesRequested()
            }
            NavRow {
                objectName: "searchRow"
                visible: foot.open && app.search.supported
                icon.name: "search"
                text: "Search old work"
                on: foot.section === "search" && foot.onPage
                onClicked: foot.searchRequested()
            }
            NavRow {
                objectName: "logsRow"
                visible: foot.open && app.logReader.supported
                icon.name: "text-x-log"
                text: "Logs"
                on: foot.section === "logs" && foot.onPage
                onClicked: foot.logsRequested()
            }
            NavRow {
                objectName: "usageRow"
                visible: foot.open
                icon.name: "office-chart-bar"
                text: "Usage"
                on: foot.section === "usage" && foot.onPage
                onClicked: foot.usageRequested()
            }
            NavRow {
                objectName: "machineRow"
                visible: foot.open
                icon.name: "speedometer"
                text: "Machine"
                on: foot.section === "machine" && foot.onPage
                onClicked: foot.machineRequested()
            }
            NavRow {
                objectName: "skillsRow"
                visible: foot.open
                icon.name: "plugins"
                text: "Skills & Plugins"
                count: foot.warnings > 0 ? foot.warnings : ""
                loud: true
                on: foot.section === "skills" && foot.onPage
                onClicked: foot.skillsRequested()
            }
        }
    }

    NavRow {
        objectName: "settingsRow"
        icon.name: "configure"
        text: "Settings"
        on: foot.section === "settings" && foot.onPage
        onClicked: foot.settingsRequested()
    }
    RowLayout {
        id: coreRow
        objectName: "coreStatus"
        Layout.fillWidth: true
        Layout.preferredHeight: Look.size(24)
        spacing: Look.s
        /// Both on one line when they fit, which saves a line on a low window; else the version has its own line below.
        readonly property bool versionBeside: width >= 11 + 8 + spacing + coreText.implicitWidth + Look.m + versionText.implicitWidth
        Rectangle {
            Layout.leftMargin: 11
            implicitWidth: 8; implicitHeight: 8; radius: 4
            color: Look.toneDot(app.connectionState === "connected" ? "good" : "bad")
        }
        Words {
            id: coreText
            Layout.fillWidth: true
            small: true
            quiet: true
            elide: Text.ElideRight
            text: app.connectionState === "connected" ? "Core " + app.coreVersion : app.connectionState === "connecting" ? "Connecting to Core..." : "Core not connected"
        }
        Words {
            id: versionText
            objectName: "appVersionLine"
            visible: coreRow.versionBeside
            small: true
            quiet: true
            text: "Switchyard " + app.appVersion
        }
    }
    Words {
        objectName: "appVersionBelow"
        visible: !coreRow.versionBeside
        Layout.fillWidth: true
        Layout.leftMargin: 11 + 8 + Look.s
        small: true
        quiet: true
        elide: Text.ElideRight
        text: "Switchyard " + app.appVersion
    }
}
