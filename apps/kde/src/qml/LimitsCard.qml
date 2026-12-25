import QtQuick
import QtQuick.Layouts

/// The limits of the plans as the tools told them (app.limits); nothing is estimated.
Panel {
    id: card
    objectName: "limitsCard"
    title: "Limits"
    readonly property var tools: app.limits.revision >= 0 ? app.limits.tools(app.limits.now) : []
    readonly property string waiting: app.limits.revision >= 0 ? app.limits.waitingLine(app.limits.now) : ""
    readonly property string suggested: app.limits.revision >= 0 ? app.limits.suggested() : ""

    component Line: Words {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        visible: text !== ""
    }

    Line { visible: card.tools.length === 0; text: "Nothing is known yet: no tool told a limit." }
    Repeater {
        model: card.tools.length
        ColumnLayout {
            id: tool
            required property int index
            readonly property var value: card.tools[index] || ({})
            Layout.fillWidth: true
            spacing: Look.m
            Repeater {
                model: (tool.value.windows || []).length
                ColumnLayout {
                    id: window
                    required property int index
                    readonly property var value: (tool.value.windows || [])[index] || ({})
                    Layout.fillWidth: true
                    spacing: Look.xs
                    RowLayout {
                        Layout.fillWidth: true
                        Words { Layout.fillWidth: true; text: window.value.label || ""; font.weight: Font.Medium }
                        Words { visible: window.value.percent >= 0; text: window.value.percent + "%"; font.weight: Font.DemiBold }
                    }
                    Rectangle {
                        objectName: "limitBar_" + tool.index + "_" + window.index
                        Layout.fillWidth: true
                        visible: window.value.percent >= 0
                        implicitHeight: 6
                        radius: 3
                        color: Look.line
                        Accessible.role: Accessible.ProgressBar
                        Accessible.name: (window.value.label || "") + ", " + window.value.percent + "%"
                        Rectangle { height: parent.height; radius: 3; color: window.value.percent >= 80 ? Brand.signalOrange : Brand.infoBlue; width: parent.width * Math.min(100, Math.max(0, window.value.percent || 0)) / 100 }
                    }
                    Line {
                        objectName: "limitLine_" + tool.index + "_" + window.index
                        quiet: true
                        text: [window.value.line, window.value.age].filter(t => !!t).join(" \u00b7 ")
                    }
                }
            }
            Line { objectName: "limitNotTold_" + tool.index; text: tool.value.notTold || "" }
            Line { text: tool.value.credits || ""; quiet: true }
            Line { text: tool.value.continues || ""; quiet: true }
            Line { text: tool.value.problem || ""; color: Look.toneInk("bad") }
        }
    }
    Rectangle { Layout.fillWidth: true; Layout.topMargin: Look.xs; implicitHeight: 1; color: Look.line }
    LimitSwitch { objectName: "continueSwitch"; key: "continue_after_limit"; text: "Continue by itself when the limit resets" }
    Line { objectName: "limitWaiting"; text: card.waiting; quiet: true }
    Line { text: "Nothing is typed into a terminal you typed in since the agent's last message; you are told that it waits."; quiet: true; small: true }
    LimitSwitch { objectName: "suggestSwitch"; key: "suggest_agent_by_limits"; text: "Suggest the tool with more left for new agents" }
    Line { objectName: "limitSuggestion"; text: card.suggested !== "" ? "now: " + app.limits.toolName(card.suggested) : ""; quiet: true }
    Line { text: app.limits.problem; color: Look.toneInk("bad") }
}
