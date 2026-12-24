import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The limits of the plans as the tools told them (app.limits); nothing is estimated.
Panel {
    id: card
    objectName: "limitsCard"
    title: "Limits"
    readonly property var tools: app.limits.revision >= 0 ? app.limits.tools(app.limits.now) : []
    readonly property string waiting: app.limits.revision >= 0 ? app.limits.waitingLine(app.limits.now) : ""
    readonly property string suggested: app.limits.revision >= 0 ? app.limits.suggested() : ""

    component Line: QQC2.Label {
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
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
            spacing: Kirigami.Units.smallSpacing
            Repeater {
                model: (tool.value.windows || []).length
                ColumnLayout {
                    id: window
                    required property int index
                    readonly property var value: (tool.value.windows || [])[index] || ({})
                    Layout.fillWidth: true
                    spacing: 1
                    RowLayout {
                        Layout.fillWidth: true
                        QQC2.Label { Layout.fillWidth: true; elide: Text.ElideRight; textFormat: Text.PlainText; text: window.value.label || "" }
                        QQC2.Label { visible: window.value.percent >= 0; textFormat: Text.PlainText; text: window.value.percent + "%"; font.bold: true }
                    }
                    Rectangle {
                        objectName: "limitBar_" + tool.index + "_" + window.index
                        Layout.fillWidth: true
                        visible: window.value.percent >= 0
                        implicitHeight: 6
                        radius: 3
                        color: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.15)
                        Accessible.role: Accessible.ProgressBar
                        Accessible.name: (window.value.label || "") + ", " + window.value.percent + "%"
                        Rectangle { height: parent.height; radius: 3; color: Brand.signalOrange; width: parent.width * Math.min(100, Math.max(0, window.value.percent || 0)) / 100 }
                    }
                    Line {
                        objectName: "limitLine_" + tool.index + "_" + window.index
                        opacity: 0.8
                        text: [window.value.line, window.value.age].filter(t => !!t).join(" \u00b7 ")
                    }
                }
            }
            Line { objectName: "limitNotTold_" + tool.index; text: tool.value.notTold || "" }
            Line { text: tool.value.credits || ""; opacity: 0.8 }
            Line { text: tool.value.continues || ""; opacity: 0.8 }
            Line { text: tool.value.problem || ""; color: Kirigami.Theme.negativeTextColor }
        }
    }
    Kirigami.Separator { Layout.fillWidth: true }
    LimitSwitch { objectName: "continueSwitch"; key: "continue_after_limit"; text: "Continue by itself when the limit resets" }
    Line { objectName: "limitWaiting"; text: card.waiting; opacity: 0.8 }
    Line { text: "Nothing is typed into a terminal you typed in since the agent's last message; you are told that it waits."; opacity: 0.7; font: Kirigami.Theme.smallFont }
    LimitSwitch { objectName: "suggestSwitch"; key: "suggest_agent_by_limits"; text: "Suggest the tool with more left for new agents" }
    Line { objectName: "limitSuggestion"; text: card.suggested !== "" ? "now: " + app.limits.toolName(card.suggested) : ""; opacity: 0.8 }
    Line { text: app.limits.problem; color: Kirigami.Theme.negativeTextColor }
}
