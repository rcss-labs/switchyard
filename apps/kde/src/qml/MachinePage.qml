import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Machine: how heavily the computer and its agents are loaded (machine.status). Asks Core every 10 seconds, and
/// only while this screen is on show.
Kirigami.Page {
    id: page
    objectName: "machinePage"
    padding: 0
    readonly property var machine: app.machine
    readonly property bool wide: width >= Kirigami.Units.gridUnit * 62
    readonly property real mainWidth: wide ? width - Math.min(Math.max(width * 0.3, Kirigami.Units.gridUnit * 19), Kirigami.Units.gridUnit * 28) : width
    // Wide and short: up to four graphs in a row. Tall enough: two by two, each graph larger.
    readonly property int graphColumns: {
        const fit = Math.max(1, Math.min(4, Math.floor(mainWidth / (Kirigami.Units.gridUnit * 16))))
        return fit > 2 && page.height > mainWidth * 0.6 ? 2 : fit
    }
    readonly property int graphRows: Math.ceil(4 / graphColumns)
    // Container, state, image, the line of its last hour, now, memory, ports, up for: the least important go first.
    readonly property var containerColumns: [
        { weight: 3, min: Kirigami.Units.gridUnit * 7 },
        { weight: 1.7, min: Kirigami.Units.gridUnit * 4.6 },
        { weight: 3, min: Kirigami.Units.gridUnit * 6, hideUnder: Kirigami.Units.gridUnit * 36 },
        { weight: 2, min: Kirigami.Units.gridUnit * 4, hideUnder: Kirigami.Units.gridUnit * 28 },
        { weight: 1, min: Kirigami.Units.gridUnit * 2.8 },
        { weight: 1.3, min: Kirigami.Units.gridUnit * 3.6 },
        { weight: 1.5, min: Kirigami.Units.gridUnit * 3.6, hideUnder: Kirigami.Units.gridUnit * 30 },
        { weight: 1.1, min: Kirigami.Units.gridUnit * 3, hideUnder: Kirigami.Units.gridUnit * 24 }
    ]
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    Accessible.name: "Machine"

    // Visible means asked: leaving the screen, or hiding the window, stops the polling.
    readonly property bool shown: visible && app.windowShown && app.connectionState === "connected"
    onShownChanged: { machine.active = shown; app.tunnels.setShown(shown) }
    Component.onCompleted: { machine.active = shown; app.tunnels.setShown(shown) }
    Component.onDestruction: machine.active = false

    /// Left running is the first card.
    function toTop() { scroll.contentItem.contentY = 0 }

    header: QQC2.ToolBar {
        position: QQC2.ToolBar.Header
        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading { level: 3; text: "Machine"; Layout.leftMargin: Kirigami.Units.smallSpacing }
            QQC2.TabBar {
                background: null
                currentIndex: page.machine.period === "day" ? 1 : 0
                QQC2.TabButton { text: "Last hour"; width: implicitWidth; onClicked: page.machine.period = "hour" }
                QQC2.TabButton { text: "Today"; width: implicitWidth; onClicked: page.machine.period = "day" }
            }
            Item { Layout.fillWidth: true }
        }
    }

    QQC2.ScrollView {
        objectName: "pageScroll"
        id: scroll
        anchors.fill: parent
        contentWidth: availableWidth
        QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
        clip: true

        ColumnLayout {
            width: scroll.availableWidth
            spacing: 0
            Item { implicitHeight: Kirigami.Units.largeSpacing }
            ColumnLayout {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                Layout.bottomMargin: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.largeSpacing

                Kirigami.PlaceholderMessage {
                    objectName: "machineMessage"
                    Layout.fillWidth: true
                    Layout.topMargin: Kirigami.Units.gridUnit * 4
                    visible: page.machine.state !== "ready"
                    icon.name: page.machine.state === "unsupported" ? "dialog-information" : page.machine.state === "error" ? "dialog-error" : "cpu"
                    text: page.machine.state === "unsupported" ? "This Switchyard Core does not report machine load"
                        : page.machine.state === "error" ? "Could not load the machine load"
                        : "Collecting data"
                    explanation: app.plainText(page.machine.state === "unsupported" || page.machine.state === "error" ? page.machine.error
                        : page.machine.state === "collecting" ? "The first figures appear within 10 seconds. Core keeps the last hour in full and the last day as one-minute averages, and starts over when it restarts."
                        : "Asking Core for the machine load.")
                    helpfulAction: page.machine.state === "error" ? retry : null
                    Kirigami.Action { id: retry; text: "Try again"; icon.name: "view-refresh"; onTriggered: page.machine.refresh() }
                }

                // Left running comes first while it has rows; then the tunnels.
                GridLayout {
                    id: instruments
                    Layout.fillWidth: true
                    columns: 1
                    rowSpacing: Kirigami.Units.largeSpacing
                    readonly property bool hasLeft: app.running.revision >= 0 && app.running.rowIds.rowCount() > 0
                    LeftRunning {
                        Layout.row: instruments.hasLeft ? 0 : 1
                        Layout.column: 0
                        Layout.fillWidth: true
                        looked: page.shown
                    }
                    TunnelsCard {
                        Layout.row: instruments.hasLeft ? 1 : 0
                        Layout.column: 0
                        Layout.fillWidth: true
                    }
                }

                GridLayout {
                    visible: page.machine.state === "ready"
                    Layout.fillWidth: true
                    columns: page.wide ? 2 : 1
                    columnSpacing: Kirigami.Units.largeSpacing
                    rowSpacing: Kirigami.Units.largeSpacing

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 2
                        spacing: Kirigami.Units.largeSpacing
                        GridLayout {
                            objectName: "machineGraphs"
                            Layout.fillWidth: true
                            columns: page.graphColumns
                            columnSpacing: Kirigami.Units.largeSpacing
                            rowSpacing: Kirigami.Units.largeSpacing
                            Repeater {
                                // A fixed count, so the cards stay put and take new figures in place: the figures under
                                // a pointer must not vanish at every poll.
                                model: page.machine.graphs.length
                                MachineGraphCard {
                                    required property int index
                                    Layout.fillWidth: true
                                    Layout.preferredWidth: 1
                                    Layout.alignment: Qt.AlignTop
                                    graph: page.machine.graphs[index] || ({})
                                    graphIndex: index
                                    plotHeight: Math.max(Kirigami.Units.gridUnit * 5, Math.min(Kirigami.Units.gridUnit * 30, (page.height - Kirigami.Units.gridUnit * 22) / page.graphRows - Kirigami.Units.gridUnit * 9))
                                }
                            }
                        }
                        Panel {
                            title: "Sessions"
                            Layout.fillWidth: true
                            DataTable {
                                objectName: "sessionsTable"
                                Layout.fillWidth: true
                                model: page.machine.sessions
                                selectable: true
                                sortable: false
                                selectedId: page.machine.selectedId
                                onRowClicked: (id) => page.machine.selectedId = id
                                // With Docker running there is a column for the containers before the folder size.
                                columns: page.machine.dockerState === "running" ? [
                                    { weight: 3, min: Kirigami.Units.gridUnit * 8 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 5.5, hideUnder: Kirigami.Units.gridUnit * 30 },
                                    { weight: 3, min: Kirigami.Units.gridUnit * 6 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 3 },
                                    { weight: 1.2, min: Kirigami.Units.gridUnit * 4, hideUnder: Kirigami.Units.gridUnit * 34 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 4.6, hideUnder: Kirigami.Units.gridUnit * 44 },
                                    { weight: 1.2, min: Kirigami.Units.gridUnit * 5.2, hideUnder: Kirigami.Units.gridUnit * 36 },
                                    { weight: 1.3, min: Kirigami.Units.gridUnit * 4.4, hideUnder: Kirigami.Units.gridUnit * 48 }
                                ] : [
                                    { weight: 3, min: Kirigami.Units.gridUnit * 8 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 5.5, hideUnder: Kirigami.Units.gridUnit * 30 },
                                    { weight: 3, min: Kirigami.Units.gridUnit * 6 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 3 },
                                    { weight: 1.2, min: Kirigami.Units.gridUnit * 4, hideUnder: Kirigami.Units.gridUnit * 34 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 4.6, hideUnder: Kirigami.Units.gridUnit * 40 },
                                    { weight: 1.3, min: Kirigami.Units.gridUnit * 4.4, hideUnder: Kirigami.Units.gridUnit * 44 }
                                ]
                            }
                            QQC2.Label {
                                visible: page.machine.sessions.count === 0
                                text: "No agent is running on this computer."
                                opacity: 0.7
                            }
                            QQC2.Label { objectName: "notMeasuredNote"; visible: text !== ""; text: app.notMeasuredNote; opacity: 0.7; font: Kirigami.Theme.smallFont }
                        }
                        Panel {
                            objectName: "containersPanel"
                            visible: page.machine.dockerState !== "none"
                            title: "Containers"
                            Layout.fillWidth: true
                            trailing: [
                                QQC2.Label { textFormat: Text.PlainText; visible: page.machine.dockerState === "running" && page.machine.containerGroups.length > 0; text: page.machine.containerSummary; opacity: 0.7 },
                                QQC2.TabBar {
                                    objectName: "containerFilter"
                                    visible: page.machine.dockerState === "running"
                                    background: null
                                    currentIndex: ["all", "agents", "others"].indexOf(page.machine.containerFilter)
                                    QQC2.TabButton { text: "All"; width: implicitWidth; onClicked: page.machine.containerFilter = "all" }
                                    QQC2.TabButton { text: "From agents"; width: implicitWidth; onClicked: page.machine.containerFilter = "agents" }
                                    QQC2.TabButton { text: "Others"; width: implicitWidth; onClicked: page.machine.containerFilter = "others" }
                                }
                            ]
                            // Docker's own words are shown as text, never as markup.
                            QQC2.Label {
                                objectName: "containersMessage"
                                textFormat: Text.PlainText
                                visible: text !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                opacity: 0.8
                                text: page.machine.containersMessage
                            }
                            DataTable {
                                id: containerTitles
                                objectName: "containerTitles"
                                visible: page.machine.dockerState === "running" && page.machine.containerGroups.length > 0
                                Layout.fillWidth: true
                                model: page.machine.containerHeader
                                sortable: false
                                columns: page.containerColumns
                            }
                            Repeater {
                                // As many groups as there are, each in place when an answer comes: the pointer is not lost at every poll.
                                model: page.machine.dockerState === "running" ? page.machine.containerGroups.length : 0
                                ColumnLayout {
                                    id: group
                                    required property int index
                                    readonly property var info: page.machine.containerGroups[index] || ({})
                                    Layout.fillWidth: true
                                    spacing: 0
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Layout.topMargin: Kirigami.Units.largeSpacing
                                        Layout.bottomMargin: Kirigami.Units.smallSpacing
                                        spacing: Kirigami.Units.smallSpacing
                                        Kirigami.Icon { source: group.info.sessionId ? "utilities-terminal-symbolic" : "package-symbolic"; isMask: true; color: Kirigami.Theme.textColor; Layout.preferredWidth: Kirigami.Units.iconSizes.small; Layout.preferredHeight: Kirigami.Units.iconSizes.small }
                                        QQC2.Label { textFormat: Text.PlainText; text: group.info.title || ""; font.bold: true; elide: Text.ElideRight; Layout.maximumWidth: Kirigami.Units.gridUnit * 22 }
                                        QQC2.Label { textFormat: Text.PlainText; text: group.info.summary || ""; opacity: 0.7; font: Kirigami.Theme.smallFont; Layout.fillWidth: true; elide: Text.ElideRight }
                                    }
                                    DataTable {
                                        objectName: "containerTable" + group.index
                                        Layout.fillWidth: true
                                        showHeader: false
                                        model: page.machine.containerGroupModel(group.index)
                                        selectable: true
                                        sortable: false
                                        selectedId: page.machine.selectedContainerId
                                        onRowClicked: (id) => page.machine.selectContainer(id)
                                        columns: page.containerColumns
                                    }
                                }
                            }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 1
                        spacing: Kirigami.Units.largeSpacing
                        ContainerDetail {
                            objectName: "containerDetail"
                            visible: page.machine.selectedContainerId !== ""
                            Layout.fillWidth: true
                            machine: page.machine
                        }
                        Panel {
                            visible: page.machine.selectedId !== "" && page.machine.selectedContainerId === ""
                            title: page.machine.selectedName
                            Layout.fillWidth: true
                            trailing: QQC2.Button {
                                objectName: "openSelectedAgent"
                                text: "Open Agent"
                                onClicked: app.openAgent(page.machine.selectedId, "terminal")
                            }
                            QQC2.Label {
                                textFormat: Text.PlainText
                                visible: text !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                opacity: 0.8
                                text: page.machine.effect
                            }
                            Flow {
                                Layout.fillWidth: true
                                Layout.topMargin: Kirigami.Units.smallSpacing
                                spacing: Kirigami.Units.largeSpacing
                                Repeater {
                                    model: page.machine.gauges
                                    RoundGauge {
                                        required property var modelData
                                        label: modelData.label; text: modelData.text; fraction: modelData.fraction; percentText: modelData.percentText
                                        width: Math.max(Kirigami.Units.gridUnit * 5, (parent.width - Kirigami.Units.largeSpacing * 3) / 4)
                                    }
                                }
                            }
                        }
                        Panel {
                            objectName: "itsContainers"
                            visible: page.machine.selectedContainerId === "" && page.machine.agentContainers.length > 0
                            title: "Its containers"
                            Layout.fillWidth: true
                            Repeater {
                                model: page.machine.agentContainers
                                QQC2.ItemDelegate {
                                    required property var modelData
                                    Layout.fillWidth: true
                                    padding: 0
                                    topPadding: Kirigami.Units.smallSpacing
                                    bottomPadding: Kirigami.Units.smallSpacing
                                    onClicked: page.machine.selectContainer(modelData.id)
                                    Accessible.name: modelData.name + ", " + modelData.text
                                    Accessible.description: "Shows this container"
                                    contentItem: RowLayout {
                                        spacing: Kirigami.Units.smallSpacing
                                        Swatch { mark: modelData.mark; round: true }
                                        QQC2.Label { textFormat: Text.PlainText; text: modelData.name; elide: Text.ElideRight; Layout.fillWidth: true }
                                        QQC2.Label { textFormat: Text.PlainText; text: modelData.text; opacity: 0.7; font.features: { "tnum": 1 } }
                                        Kirigami.Icon { source: "go-next-symbolic"; Layout.preferredWidth: Kirigami.Units.iconSizes.small; Layout.preferredHeight: Kirigami.Units.iconSizes.small; opacity: 0.6 }
                                    }
                                }
                            }
                        }
                        Panel {
                            visible: page.machine.selectedId !== "" && page.machine.selectedContainerId === ""
                            title: "Its processes"
                            Layout.fillWidth: true
                            trailing: QQC2.Label { textFormat: Text.PlainText; text: page.machine.processSummary; opacity: 0.7 }
                            Repeater { model: page.machine.processes; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                            QQC2.Label { visible: page.machine.processes.length === 0; text: "No process of this agent is running."; opacity: 0.7 }
                        }
                        Panel {
                            title: "This computer today"
                            Layout.fillWidth: true
                            Repeater { model: page.machine.today; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                            QQC2.Label { visible: !page.machine.hasToday; text: "Collecting data. Today's figures appear after Core has sampled for a while."; opacity: 0.7; wrapMode: Text.Wrap; Layout.fillWidth: true }
                        }
                        Panel {
                            objectName: "dockerPanel"
                            visible: page.machine.dockerState === "running"
                            title: "Docker"
                            Layout.fillWidth: true
                            trailing: QQC2.Label { textFormat: Text.PlainText; text: page.machine.dockerEngine; opacity: 0.7 }
                            Repeater { model: page.machine.dockerFacts; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                        }
                    }
                }
            }
        }
    }
}
