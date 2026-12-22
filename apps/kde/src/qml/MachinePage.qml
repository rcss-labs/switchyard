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
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    Accessible.name: "Machine"

    // Visible means asked: leaving the screen, or hiding the window, stops the polling.
    readonly property bool shown: visible && app.windowShown && app.connectionState === "connected"
    onShownChanged: machine.active = shown
    Component.onCompleted: machine.active = shown
    Component.onDestruction: machine.active = false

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
                                columns: [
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
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 1
                        spacing: Kirigami.Units.largeSpacing
                        Panel {
                            visible: page.machine.selectedId !== ""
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
                            visible: page.machine.selectedId !== ""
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
                    }
                }
            }
        }
    }
}
