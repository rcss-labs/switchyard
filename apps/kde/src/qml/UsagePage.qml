import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Usage: what the agents cost, how long they worked and how long they waited for the owner (usage.history).
Rectangle {
    id: page
    objectName: "usagePage"
    color: Look.page
    readonly property var usage: app.usageHistory
    readonly property bool wide: width >= Look.size(18) * 62
    readonly property bool tokens: usage.metric === "tokens"
    Accessible.name: "Usage"

    onVisibleChanged: if (visible) usage.refresh()
    Component.onCompleted: if (visible) usage.refresh()
    Connections {
        target: app
        function onConnectionStateChanged() { if (page.visible && app.connectionState === "connected") page.usage.refresh() }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageHeader {
            objectName: "usageHeader"
            title: "Usage"
            sub: "Cost, tokens and time, all agents"
            Segments {
                prefix: "days_"
                Accessible.name: "Time shown"
                options: [{ id: "7", label: "7 days" }, { id: "30", label: "30 days" }, { id: "90", label: "90 days" }]
                current: String(page.usage.days)
                onPicked: (id) => page.usage.days = Number(id)
            }
        }
        FilterBar {
            Segments {
                objectName: "splitTabs"
                prefix: "split_"
                Accessible.name: "Split"
                options: [{ id: "model", label: "By model" }, { id: "tool", label: "By tool" }]
                current: page.usage.splitByModel ? "model" : "tool"
                onPicked: (id) => page.usage.splitByModel = id === "model"
            }
            Segments {
                prefix: "metric_"
                Accessible.name: "Figure"
                options: [{ id: "cost", label: "Cost" }, { id: "tokens", label: "Tokens" }]
                current: page.tokens ? "tokens" : "cost"
                onPicked: (id) => page.usage.metric = id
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

                LimitsCard { visible: app.limits.supported; Layout.fillWidth: true }

                // Plain messages instead of figures.
                EmptyNote {
                    objectName: "usageMessage"
                    Layout.fillWidth: true
                    Layout.topMargin: Look.xl * 2
                    visible: page.usage.state !== "ready"
                    iconName: page.usage.state === "unsupported" ? "dialog-information" : page.usage.state === "error" ? "dialog-error" : "office-chart-bar"
                    title: page.usage.state === "unsupported" ? "This Switchyard Core does not report usage history"
                        : page.usage.state === "error" ? "Could not load the usage history"
                        : page.usage.state === "loading" ? "Loading usage"
                        : "No usage in these " + page.usage.days + " days"
                    text: app.plainText(page.usage.state === "unsupported" ? page.usage.error
                        : page.usage.state === "error" ? page.usage.error
                        : page.usage.state === "loading" ? ""
                        : "Cost, tokens and time appear here once an agent has run. Core starts counting when it starts.")
                    ActionButton { visible: page.usage.state === "error"; text: "Try again"; icon.name: "view-refresh"; onClicked: page.usage.refresh() }
                }

                GridLayout {
                    visible: page.usage.state === "ready"
                    Layout.fillWidth: true
                    columns: page.width >= Look.size(18) * 56 ? 5 : page.width >= Look.size(18) * 34 ? 3 : 2
                    columnSpacing: Look.l
                    rowSpacing: Look.l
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
                    columnSpacing: Look.l
                    rowSpacing: Look.l

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 2
                        spacing: Look.l
                        Panel {
                            title: page.tokens ? "Tokens per day" : "Cost per day"
                            Layout.fillWidth: true
                            // The total of the period, or of the day under the pointer, one figure for each colour.
                            Flow {
                                objectName: "chartLegend"
                                visible: page.usage.chartMessage === ""
                                Layout.fillWidth: true
                                spacing: Look.l
                                Words {
                                    text: chart.hovered >= 0 ? page.usage.chart[chart.hovered].label : "Total"
                                    quiet: true
                                }
                                Repeater {
                                    model: page.usage.legend
                                    RowLayout {
                                        required property var modelData
                                        spacing: Look.xs
                                        Rectangle { width: Look.s; height: width; radius: 2; color: chart.colorOf(modelData.color) }
                                        Words {
                                            text: modelData.label + " " + (chart.hovered >= 0 ? page.usage.dayInfo(chart.hovered)[modelData.key] : modelData.text)
                                            font.features: { "tnum": 1 }
                                        }
                                    }
                                }
                            }
                            Words {
                                objectName: "chartMessage"
                                visible: page.usage.chartMessage !== ""
                                Layout.fillWidth: true
                                Layout.topMargin: Look.size(18) * 2
                                Layout.bottomMargin: Look.size(18) * 2
                                wrapMode: Text.Wrap
                                horizontalAlignment: Text.AlignHCenter
                                quiet: true
                                text: page.usage.chartMessage
                            }
                            UsageChart {
                                id: chart
                                visible: page.usage.chartMessage === ""
                                Layout.fillWidth: true
                                Layout.preferredHeight: Math.max(Look.size(18) * 12, Math.min(Look.size(18) * 48, page.height * 0.46))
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
                                    { weight: 3.4, min: Look.size(18) * 6.5 },
                                    { weight: 2, min: Look.size(18) * 4, hideUnder: Look.size(18) * 40 },
                                    { weight: 1.3, min: Look.size(18) * 3.6 },
                                    { weight: 1, min: Look.size(18) * 2.8 },
                                    { weight: 1.3, min: Look.size(18) * 4, hideUnder: Look.size(18) * 34 },
                                    { weight: 1.4, min: Look.size(18) * 4.2, hideUnder: Look.size(18) * 32 },
                                    { weight: 1.2, min: Look.size(18) * 3.8, hideUnder: Look.size(18) * 37 },
                                    { weight: 1.1, min: Look.size(18) * 3.6, hideUnder: Look.size(18) * 30 },
                                    { weight: 1, min: Look.size(18) * 3, hideUnder: Look.size(18) * 39 }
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
                                    { weight: 4, min: Look.size(18) * 7 },
                                    { weight: 1.4, min: Look.size(18) * 5, hideUnder: Look.size(18) * 44 },
                                    { weight: 1.4, min: Look.size(18) * 5, hideUnder: Look.size(18) * 38 },
                                    { weight: 1.6, min: Look.size(18) * 5.5, hideUnder: Look.size(18) * 32 },
                                    { weight: 1.4, min: Look.size(18) * 5 },
                                    { weight: 1, min: Look.size(18) * 3.6 },
                                    { weight: 1.3, min: Look.size(18) * 5.2 },
                                    { weight: 1, min: Look.size(18) * 3.8, hideUnder: Look.size(18) * 50 },
                                    { weight: 1, min: Look.size(18) * 4.4 }
                                ]
                            }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: 1
                        Layout.maximumWidth: page.wide ? Look.size(18) * 30 : -1
                        spacing: Look.l
                        ModelDetail { objectName: "modelDetail"; visible: page.usage.showModels && page.usage.modelDetail.name !== undefined; Layout.fillWidth: true; usage: page.usage }
                        Panel {
                            title: "Who took the most"
                            Layout.fillWidth: true
                            trailing: Dropdown {
                                id: dimension
                                implicitWidth: Look.size(160)
                                readonly property var values: ["session", "agent", "model", "repository"]
                                model: ["Session", "Agent", "Model", "Repository"]
                                currentIndex: Math.max(0, values.indexOf(page.usage.dimension))
                                onActivated: page.usage.dimension = values[currentIndex]
                                Accessible.name: "Group by"
                            }
                            Words {
                                objectName: "groupsMessage"
                                visible: page.usage.groupsMessage !== ""
                                Layout.fillWidth: true
                                wrapMode: Text.Wrap
                                quiet: true
                                text: page.usage.groupsMessage
                            }
                            Repeater {
                                model: page.usage.groups
                                ColumnLayout {
                                    required property var modelData
                                    Layout.fillWidth: true
                                    spacing: Look.xs
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Words { text: modelData.name; Layout.fillWidth: true }
                                        Words { text: modelData.note; quiet: true; small: true }
                                        Words { text: modelData.text; Layout.minimumWidth: Look.size(63); horizontalAlignment: Text.AlignRight }
                                    }
                                    Rectangle {
                                        Layout.fillWidth: true
                                        implicitHeight: Look.xs
                                        radius: height / 2
                                        color: Look.line
                                        Rectangle {
                                            width: Math.max(2, parent.width * modelData.bar); height: parent.height; radius: height / 2
                                            color: modelData.agent === "codex" ? chart.codexColor : modelData.agent === "claude" ? chart.claudeColor : Look.edge
                                        }
                                    }
                                }
                            }
                        }
                        Panel {
                            title: "What was done"
                            Layout.fillWidth: true
                            Repeater { model: page.usage.facts; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                            Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line; visible: page.usage.costFacts.length > 0 }
                            Repeater { model: page.usage.costFacts; FactRow { required property var modelData; name: modelData.name; value: modelData.value } }
                        }
                    }
                }
            }
        }
    }
}
