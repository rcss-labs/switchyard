import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Usage: what the agents cost, how long they worked and how long they waited for the owner (usage.history).
Kirigami.Page {
    id: page
    objectName: "usagePage"
    padding: 0
    readonly property var usage: app.usageHistory
    readonly property bool wide: width >= Kirigami.Units.gridUnit * 62
    readonly property bool tokens: usage.metric === "tokens"
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false
    Accessible.name: "Usage"

    onVisibleChanged: if (visible) usage.refresh()
    Component.onCompleted: if (visible) usage.refresh()
    Connections {
        target: app
        function onConnectionStateChanged() { if (page.visible && app.connectionState === "connected") page.usage.refresh() }
    }

    header: QQC2.ToolBar {
        position: QQC2.ToolBar.Header
        contentItem: RowLayout {
            spacing: Kirigami.Units.largeSpacing
            Kirigami.Heading { level: 3; text: "Usage"; Layout.leftMargin: Kirigami.Units.smallSpacing }
            QQC2.TabBar {
                id: period
                background: null
                currentIndex: [7, 30, 90].indexOf(page.usage.days)
                Repeater {
                    model: [7, 30, 90]
                    QQC2.TabButton { required property int modelData; text: modelData + " days"; width: implicitWidth; onClicked: page.usage.days = modelData }
                }
            }
            Item { Layout.fillWidth: true }
            QQC2.TabBar {
                objectName: "splitTabs"
                background: null
                currentIndex: page.usage.splitByModel ? 0 : 1
                QQC2.TabButton { text: "By model"; width: implicitWidth; onClicked: page.usage.splitByModel = true }
                QQC2.TabButton { text: "By tool"; width: implicitWidth; onClicked: page.usage.splitByModel = false }
            }
            QQC2.TabBar {
                background: null
                currentIndex: page.tokens ? 1 : 0
                QQC2.TabButton { text: "Cost"; width: implicitWidth; onClicked: page.usage.metric = "cost" }
                QQC2.TabButton { text: "Tokens"; width: implicitWidth; onClicked: page.usage.metric = "tokens" }
            }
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

                LimitsCard { visible: app.limits.supported; Layout.fillWidth: true }

                // Plain messages instead of figures.
                Kirigami.PlaceholderMessage {
                    objectName: "usageMessage"
                    Layout.fillWidth: true
                    Layout.topMargin: Kirigami.Units.gridUnit * 4
                    visible: page.usage.state !== "ready"
                    icon.name: page.usage.state === "unsupported" ? "dialog-information" : page.usage.state === "error" ? "dialog-error" : "office-chart-bar"
                    text: page.usage.state === "unsupported" ? "This Switchyard Core does not report usage history"
                        : page.usage.state === "error" ? "Could not load the usage history"
                        : page.usage.state === "loading" ? "Loading usage"
                        : "No usage in these " + page.usage.days + " days"
                    explanation: app.plainText(page.usage.state === "unsupported" ? page.usage.error
                        : page.usage.state === "error" ? page.usage.error
                        : page.usage.state === "loading" ? ""
                        : "Cost, tokens and time appear here once an agent has run. Core starts counting when it starts.")
                    helpfulAction: page.usage.state === "error" ? retry : null
                    Kirigami.Action { id: retry; text: "Try again"; icon.name: "view-refresh"; onTriggered: page.usage.refresh() }
                }

                GridLayout {
                    visible: page.usage.state === "ready"
                    Layout.fillWidth: true
                    columns: page.width >= Kirigami.Units.gridUnit * 56 ? 5 : page.width >= Kirigami.Units.gridUnit * 34 ? 3 : 2
                    columnSpacing: Kirigami.Units.largeSpacing
                    rowSpacing: Kirigami.Units.largeSpacing
                    Repeater {
                        model: page.usage.figures
                        FigureTile {
                            required property var modelData
                            Layout.fillWidth: true
                            Layout.preferredWidth: 1
                            label: modelData.label; value: modelData.value; note: modelData.note
                        }
                    }
                }

                Kirigami.InlineMessage {
                    Layout.fillWidth: true
                    visible: page.usage.state === "ready" && page.usage.notes.length > 0
                    type: Kirigami.MessageType.Information
                    text: app.plainText(page.usage.notes.join("\n"))
                }

                GridLayout {
                    visible: page.usage.state === "ready"
                    Layout.fillWidth: true
                    columns: page.wide ? 2 : 1
                    columnSpacing: Kirigami.Units.largeSpacing
                    rowSpacing: Kirigami.Units.largeSpacing

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 2
                        spacing: Kirigami.Units.largeSpacing
                        Panel {
                            title: page.tokens ? "Tokens per day" : "Cost per day"
                            Layout.fillWidth: true
                            // The total of the period, or of the day under the pointer, one figure for each colour.
                            Flow {
                                objectName: "chartLegend"
                                visible: page.usage.chartMessage === ""
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.largeSpacing
                                QQC2.Label {
                                    textFormat: Text.PlainText
                                    text: chart.hovered >= 0 ? page.usage.chart[chart.hovered].label : "Total"
                                    opacity: 0.7
                                }
                                Repeater {
                                    model: page.usage.legend
                                    RowLayout {
                                        required property var modelData
                                        spacing: Kirigami.Units.smallSpacing
                                        Rectangle { width: Kirigami.Units.smallSpacing * 2; height: width; radius: 2; color: chart.colorOf(modelData.color) }
                                        QQC2.Label {
                                            textFormat: Text.PlainText
                                            text: modelData.label + " " + (chart.hovered >= 0 ? page.usage.dayInfo(chart.hovered)[modelData.key] : modelData.text)
                                            font.features: { "tnum": 1 }
                                        }
                                    }
                                }
                            }
                            QQC2.Label {
                                textFormat: Text.PlainText
                                objectName: "chartMessage"
                                visible: page.usage.chartMessage !== ""
                                Layout.fillWidth: true
                                Layout.topMargin: Kirigami.Units.gridUnit * 2
                                Layout.bottomMargin: Kirigami.Units.gridUnit * 2
                                wrapMode: Text.Wrap
                                horizontalAlignment: Text.AlignHCenter
                                opacity: 0.7
                                text: page.usage.chartMessage
                            }
                            UsageChart {
                                id: chart
                                visible: page.usage.chartMessage === ""
                                Layout.fillWidth: true
                                Layout.preferredHeight: Math.max(Kirigami.Units.gridUnit * 12, Math.min(Kirigami.Units.gridUnit * 48, page.height * 0.46))
                                days: page.usage.chart
                                ticks: page.usage.chartTicks
                                summary: page.usage.summary
                            }
                        }
                        Panel {
                            title: "Models"
                            objectName: "modelsPanel"
                            visible: page.usage.showModels
                            Layout.fillWidth: true
                            DataTable {
                                objectName: "modelsTable"
                                Layout.fillWidth: true
                                model: page.usage.modelRows
                                selectable: true
                                sortable: false
                                selectedId: page.usage.selectedModel
                                onRowClicked: (id) => page.usage.selectedModel = id
                                columns: [
                                    { weight: 3.4, min: Kirigami.Units.gridUnit * 6.5 },
                                    { weight: 2, min: Kirigami.Units.gridUnit * 4, hideUnder: Kirigami.Units.gridUnit * 40 },
                                    { weight: 1.3, min: Kirigami.Units.gridUnit * 3.6 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 2.8 },
                                    { weight: 1.3, min: Kirigami.Units.gridUnit * 4, hideUnder: Kirigami.Units.gridUnit * 34 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 4.2, hideUnder: Kirigami.Units.gridUnit * 32 },
                                    { weight: 1.2, min: Kirigami.Units.gridUnit * 3.8, hideUnder: Kirigami.Units.gridUnit * 37 },
                                    { weight: 1.1, min: Kirigami.Units.gridUnit * 3.6, hideUnder: Kirigami.Units.gridUnit * 30 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 3, hideUnder: Kirigami.Units.gridUnit * 39 }
                                ]
                            }
                        }
                        Panel {
                            title: "Agents"
                            Layout.fillWidth: true
                            DataTable {
                                objectName: "usageTable"
                                Layout.fillWidth: true
                                model: page.usage.rows
                                columns: [
                                    { weight: 4, min: Kirigami.Units.gridUnit * 7 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 5, hideUnder: Kirigami.Units.gridUnit * 44 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 5, hideUnder: Kirigami.Units.gridUnit * 38 },
                                    { weight: 1.6, min: Kirigami.Units.gridUnit * 5.5, hideUnder: Kirigami.Units.gridUnit * 32 },
                                    { weight: 1.4, min: Kirigami.Units.gridUnit * 5 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 3.6 },
                                    { weight: 1.3, min: Kirigami.Units.gridUnit * 5.2 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 3.8, hideUnder: Kirigami.Units.gridUnit * 50 },
                                    { weight: 1, min: Kirigami.Units.gridUnit * 4.4 }
                                ]
                            }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 1
                        Layout.maximumWidth: page.wide ? Kirigami.Units.gridUnit * 30 : -1
                        spacing: Kirigami.Units.largeSpacing
                        ModelDetail { objectName: "modelDetail"; visible: page.usage.showModels && page.usage.modelDetail.name !== undefined; Layout.fillWidth: true; usage: page.usage }
                        Panel {
                            title: "Who took the most"
                            Layout.fillWidth: true
                            trailing: QQC2.ComboBox {
                                id: dimension
                                readonly property var values: ["session", "agent", "model", "repository"]
                                model: ["Session", "Agent", "Model", "Repository"]
                                currentIndex: Math.max(0, values.indexOf(page.usage.dimension))
                                onActivated: page.usage.dimension = values[currentIndex]
                                Accessible.name: "Group by"
                            }
                            QQC2.Label {
                                textFormat: Text.PlainText
                                objectName: "groupsMessage"
                                visible: page.usage.groupsMessage !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                opacity: 0.7
                                text: page.usage.groupsMessage
                            }
                            Repeater {
                                model: page.usage.groups
                                ColumnLayout {
                                    required property var modelData
                                    Layout.fillWidth: true
                                    spacing: 2
                                    RowLayout {
                                        Layout.fillWidth: true
                                        QQC2.Label { textFormat: Text.PlainText; text: modelData.name; elide: Text.ElideRight; Layout.fillWidth: true }
                                        QQC2.Label { textFormat: Text.PlainText; text: modelData.note; opacity: 0.6; font: Kirigami.Theme.smallFont }
                                        QQC2.Label { textFormat: Text.PlainText; text: modelData.text; Layout.minimumWidth: Kirigami.Units.gridUnit * 3.5; horizontalAlignment: Text.AlignRight }
                                    }
                                    Rectangle {
                                        Layout.fillWidth: true
                                        implicitHeight: Kirigami.Units.smallSpacing
                                        radius: height / 2
                                        color: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.10)
                                        Rectangle {
                                            width: Math.max(2, parent.width * modelData.bar); height: parent.height; radius: height / 2
                                            color: modelData.agent === "codex" ? chart.codexColor : modelData.agent === "claude" ? chart.claudeColor : Kirigami.Theme.disabledTextColor
                                        }
                                    }
                                }
                            }
                        }
                        Panel {
                            title: "What was done"
                            Layout.fillWidth: true
                            Repeater { model: page.usage.facts; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                            Kirigami.Separator { Layout.fillWidth: true; visible: page.usage.costFacts.length > 0 }
                            Repeater { model: page.usage.costFacts; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                        }
                    }
                }
            }
        }
    }
}
