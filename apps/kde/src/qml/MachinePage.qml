import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T

/// Machine: how heavily the computer and its agents are loaded (machine.status). Asks Core every 10 seconds, and
/// only while this screen is on show.
Rectangle {
    id: page
    objectName: "machinePage"
    color: Look.page
    readonly property var machine: app.machine
    readonly property bool wide: width >= Look.size(18) * 62
    readonly property real mainWidth: wide ? width - Math.min(Math.max(width * 0.3, Look.size(18) * 19), Look.size(18) * 28) : width
    // Wide and short: up to four graphs in a row. Tall enough: two by two, each graph larger.
    readonly property int graphColumns: {
        const fit = Math.max(1, Math.min(4, Math.floor(mainWidth / (Look.size(18) * 16))))
        return fit > 2 && page.height > mainWidth * 0.6 ? 2 : fit
    }
    readonly property int graphRows: Math.ceil(4 / graphColumns)
    // Container, state, image, the line of its last hour, now, memory, ports, up for: the least important go first.
    readonly property var containerColumns: [
        { weight: 3, min: Look.size(18) * 7 },
        { weight: 1.7, min: Look.size(18) * 4.6 },
        { weight: 3, min: Look.size(18) * 6, hideUnder: Look.size(18) * 36 },
        { weight: 2, min: Look.size(18) * 4, hideUnder: Look.size(18) * 28 },
        { weight: 1, min: Look.size(18) * 2.8 },
        { weight: 1.3, min: Look.size(18) * 3.6 },
        { weight: 1.5, min: Look.size(18) * 3.6, hideUnder: Look.size(18) * 30 },
        { weight: 1.1, min: Look.size(18) * 3, hideUnder: Look.size(18) * 24 }
    ]
    Accessible.name: "Machine"

    // Visible means asked: leaving the screen, or hiding the window, stops the polling.
    readonly property bool shown: visible && app.windowShown && app.connectionState === "connected"
    onShownChanged: { machine.active = shown; app.tunnels.setShown(shown) }
    Component.onCompleted: { machine.active = shown; app.tunnels.setShown(shown) }
    Component.onDestruction: machine.active = false

    /// Left running is the first card.
    function toTop() { scroll.contentY = 0 }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            objectName: "machineHeader"
            title: "Machine"
            sub: "This computer and what agents run on it"
            Segments {
                prefix: "period_"
                Accessible.name: "Time shown"
                options: [{ id: "hour", label: "Last hour" }, { id: "day", label: "Today" }]
                current: page.machine.period === "day" ? "day" : "hour"
                onPicked: (id) => page.machine.period = id
            }
        }
        PageBody {
            objectName: "pageScroll"
            id: scroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            maxWidth: 1280

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Look.l

                EmptyNote {
                    objectName: "machineMessage"
                    Layout.fillWidth: true
                    Layout.topMargin: Look.xl * 2
                    visible: page.machine.state !== "ready"
                    iconName: page.machine.state === "unsupported" ? "dialog-information" : page.machine.state === "error" ? "dialog-error" : "cpu"
                    title: page.machine.state === "unsupported" ? "This Switchyard Core does not report machine load"
                        : page.machine.state === "error" ? "Could not load the machine load"
                        : "Collecting data"
                    text: app.plainText(page.machine.state === "unsupported" || page.machine.state === "error" ? page.machine.error
                        : page.machine.state === "collecting" ? "The first figures appear within 10 seconds. Core keeps the last hour in full and the last day as one-minute averages, and starts over when it restarts."
                        : "Asking Core for the machine load.")
                    ActionButton { visible: page.machine.state === "error"; text: "Try again"; icon.name: "view-refresh"; onClicked: page.machine.refresh() }
                }

                // Left running comes first while it has rows; then the tunnels.
                GridLayout {
                    id: instruments
                    Layout.fillWidth: true
                    columns: 1
                    rowSpacing: Look.l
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
                    columnSpacing: Look.l
                    rowSpacing: Look.l

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 2
                        spacing: Look.l
                        GridLayout {
                            objectName: "machineGraphs"
                            Layout.fillWidth: true
                            columns: page.graphColumns
                            columnSpacing: Look.l
                            rowSpacing: Look.l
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
                                    plotHeight: Math.max(Look.size(18) * 5, Math.min(Look.size(18) * 30, (page.height - Look.size(18) * 22) / page.graphRows - Look.size(18) * 9))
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
                                    { weight: 3, min: Look.size(18) * 8 },
                                    { weight: 1.4, min: Look.size(18) * 5.5, hideUnder: Look.size(18) * 30 },
                                    { weight: 3, min: Look.size(18) * 6 },
                                    { weight: 1, min: Look.size(18) * 3 },
                                    { weight: 1.2, min: Look.size(18) * 4, hideUnder: Look.size(18) * 34 },
                                    { weight: 1.4, min: Look.size(18) * 4.6, hideUnder: Look.size(18) * 44 },
                                    { weight: 1.2, min: Look.size(18) * 5.2, hideUnder: Look.size(18) * 36 },
                                    { weight: 1.3, min: Look.size(18) * 4.4, hideUnder: Look.size(18) * 48 }
                                ] : [
                                    { weight: 3, min: Look.size(18) * 8 },
                                    { weight: 1.4, min: Look.size(18) * 5.5, hideUnder: Look.size(18) * 30 },
                                    { weight: 3, min: Look.size(18) * 6 },
                                    { weight: 1, min: Look.size(18) * 3 },
                                    { weight: 1.2, min: Look.size(18) * 4, hideUnder: Look.size(18) * 34 },
                                    { weight: 1.4, min: Look.size(18) * 4.6, hideUnder: Look.size(18) * 40 },
                                    { weight: 1.3, min: Look.size(18) * 4.4, hideUnder: Look.size(18) * 44 }
                                ]
                            }
                            Words {
                                visible: page.machine.sessions.count === 0
                                text: "No agent is running on this computer."
                                quiet: true
                            }
                            Words { objectName: "notMeasuredNote"; Layout.fillWidth: true; visible: text !== ""; text: app.notMeasuredNote; wrapMode: Text.Wrap; quiet: true; small: true }
                        }
                        Panel {
                            objectName: "containersPanel"
                            visible: page.machine.dockerState !== "none"
                            title: "Containers"
                            Layout.fillWidth: true
                            trailing: [
                                Words { visible: page.machine.dockerState === "running" && page.machine.containerGroups.length > 0; text: page.machine.containerSummary; quiet: true; small: true },
                                Segments {
                                    objectName: "containerFilter"
                                    prefix: "containers_"
                                    Accessible.name: "Which containers"
                                    visible: page.machine.dockerState === "running"
                                    options: [{ id: "all", label: "All" }, { id: "agents", label: "From agents" }, { id: "others", label: "Others" }]
                                    current: page.machine.containerFilter
                                    onPicked: (id) => page.machine.containerFilter = id
                                }
                            ]
                            // Docker's own words are shown as text, never as markup.
                            Words {
                                objectName: "containersMessage"
                                visible: text !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                quiet: true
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
                                        Layout.topMargin: Look.m
                                        Layout.bottomMargin: Look.xs
                                        spacing: Look.s
                                        Glyph { source: group.info.sessionId ? "utilities-terminal-symbolic" : "package-symbolic"; size: 16 }
                                        Words { text: group.info.title || ""; font.weight: Font.DemiBold; Layout.maximumWidth: Look.size(396) }
                                        Words { text: group.info.summary || ""; quiet: true; small: true; Layout.fillWidth: true }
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
                        spacing: Look.l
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
                            trailing: ActionButton {
                                objectName: "openSelectedAgent"
                                text: "Open Agent"
                                onClicked: app.openAgent(page.machine.selectedId, "terminal")
                            }
                            Words {
                                visible: text !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                quiet: true
                                text: page.machine.effect
                            }
                            Flow {
                                Layout.fillWidth: true
                                Layout.topMargin: Look.s
                                spacing: Look.l
                                Repeater {
                                    model: page.machine.gauges
                                    RoundGauge {
                                        required property var modelData
                                        label: modelData.label; text: modelData.text; fraction: modelData.fraction; percentText: modelData.percentText
                                        width: Math.max(Look.size(18) * 5, (parent.width - Look.l * 3) / 4)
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
                                T.ItemDelegate {
                                    id: its
                                    required property var modelData
                                    Layout.fillWidth: true
                                    implicitHeight: Look.control
                                    hoverEnabled: true
                                    onClicked: page.machine.selectContainer(modelData.id)
                                    Accessible.name: modelData.name + ", " + modelData.text
                                    Accessible.description: "Shows this container"
                                    background: Rectangle { radius: Look.radius; color: its.hovered ? Look.hover : "transparent"; border.width: its.visualFocus ? 2 : 0; border.color: Look.focus }
                                    contentItem: RowLayout {
                                        spacing: Look.s
                                        Swatch { mark: its.modelData.mark; round: true }
                                        Words { text: its.modelData.name; Layout.fillWidth: true }
                                        Words { text: its.modelData.text; quiet: true; font.features: { "tnum": 1 } }
                                        Glyph { source: "go-next-symbolic"; size: 16 }
                                    }
                                }
                            }
                        }
                        Panel {
                            visible: page.machine.selectedId !== "" && page.machine.selectedContainerId === ""
                            title: "Its processes"
                            Layout.fillWidth: true
                            trailing: Words { text: page.machine.processSummary; quiet: true; small: true }
                            Repeater { model: page.machine.processes; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                            Words { visible: page.machine.processes.length === 0; text: "No process of this agent is running."; quiet: true }
                        }
                        Panel {
                            title: "This computer today"
                            Layout.fillWidth: true
                            Repeater { model: page.machine.today; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                            Words { visible: !page.machine.hasToday; text: "Collecting data. Today's figures appear after Core has sampled for a while."; quiet: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
                        }
                        Panel {
                            objectName: "dockerPanel"
                            visible: page.machine.dockerState === "running"
                            title: "Docker"
                            Layout.fillWidth: true
                            trailing: Words { text: page.machine.dockerEngine; quiet: true; small: true }
                            Repeater { model: page.machine.dockerFacts; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                        }
                    }
                }
            }
        }
    }
}
