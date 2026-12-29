import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Templates as T

/// The engines of an agent, above its terminal: one tab for each, in the order of first use, and "+" for another one.
/// Choosing a tab only looks at it.
Rectangle {
    id: bar
    objectName: "engineBar"
    property string agentId
    property var tabs: []
    /// The engine whose tab is in front.
    property string shownAgent
    /// Core would take a switch of this agent.
    property bool offered: true
    /// A switch waits or is under way: no other one is offered.
    property bool switching: false
    signal picked(string agent)
    signal addAsked(string agent, string name)

    readonly property bool full: ["claude", "codex", "opencode"].every(engine => tabs.some(tab => tab.agent === engine))
    implicitHeight: row.implicitHeight + Look.xs * 2
    color: Look.side

    /// "+" was pressed and Core has not answered.
    property bool asked: false
    onAgentIdChanged: { asked = false; menu.close() }
    Connections {
        target: app.engineSwitch
        function onOptionsLoaded(id, options) {
            if (id !== bar.agentId || !bar.asked) return
            bar.asked = false
            menu.options = app.limits.offerOrder(options.filter(option => !bar.tabs.some(tab => tab.agent === option.agent)), app.limits.now)
            menu.popup(add, 0, add.height + Look.xs)
        }
        function onFailed(id, call) { if (id === bar.agentId && call === "sessions.switch_options") bar.asked = false }
    }

    RowLayout {
        id: row
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.l; rightMargin: Look.l }
        spacing: Look.xs
        Repeater {
            // By number: a report of the agent must not take the keyboard from a tab.
            model: bar.tabs.length
            T.AbstractButton {
                id: tab
                required property int index
                readonly property var engine: bar.tabs[index] || ({})
                objectName: "engineTab_" + engine.agent
                text: (engine.name || "") + (engine.paused ? " \u00b7 paused" : "")
                checkable: true
                checked: bar.shownAgent === engine.agent
                Layout.fillWidth: true
                Layout.maximumWidth: implicitWidth
                implicitHeight: Look.control
                implicitWidth: label.implicitWidth + Look.size(28)
                hoverEnabled: true
                focusPolicy: Qt.StrongFocus
                // A click checks by itself; what is in front is the page's to say.
                onClicked: { bar.picked(engine.agent); checked = Qt.binding(() => bar.shownAgent === engine.agent) }
                Accessible.role: Accessible.PageTab
                Accessible.name: (engine.name || "") + (engine.working ? ", working" : ", paused")
                contentItem: Item {
                    RowLayout {
                        id: label
                        anchors.centerIn: parent
                        width: Math.min(implicitWidth, parent.width - Look.s)
                        spacing: Look.s
                        Words { Layout.fillWidth: true; text: tab.text; quiet: !tab.checked; font.weight: Font.Medium }
                        Rectangle { visible: tab.engine.working === true; implicitWidth: Look.size(8); implicitHeight: implicitWidth; radius: width / 2; color: Look.toneDot("good") }
                    }
                }
                background: Rectangle {
                    radius: Look.radius
                    color: tab.checked ? Look.pick : tab.hovered ? Look.hover : "transparent"
                    border.width: tab.visualFocus ? 2 : 0
                    border.color: Look.focus
                }
            }
        }
        ActionButton {
            id: add
            objectName: "engineAdd"
            visible: bar.offered && !bar.full
            kind: "ghost"
            icon.name: "list-add"
            tip: "Continue with another engine"
            enabled: !bar.switching
            onClicked: { bar.asked = true; app.engineSwitch.options(bar.agentId) }
        }
        Item { Layout.fillWidth: true }
    }
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }

    QQC2.Menu {
        id: menu
        objectName: "engineMenu"
        property var options: []
        width: Look.size(340)
        QQC2.MenuItem {
            objectName: "engineNone"
            visible: menu.options.length === 0
            height: visible ? implicitHeight : 0
            enabled: false
            text: "No other engine is available."
        }
        Repeater {
            model: menu.options
            delegate: QQC2.MenuItem {
                id: choice
                required property var modelData
                /// Why it cannot be chosen, or what to know before.
                readonly property string note: modelData.available ? modelData.warning : modelData.reason
                readonly property string limit: app.limits.limitWords(modelData, app.limits.now)
                objectName: "engineAdd_" + modelData.agent
                text: "Continue with " + modelData.name
                enabled: modelData.available
                Accessible.name: [text, limit, note].filter(part => part !== "").join(". ")
                contentItem: Column {
                    leftPadding: Look.s
                    rightPadding: Look.s
                    topPadding: Look.xs
                    bottomPadding: Look.xs
                    opacity: choice.enabled ? 1 : 0.6
                    Words { width: parent.width - Look.s * 2; text: choice.text }
                    Words { width: parent.width - Look.s * 2; visible: text !== ""; text: choice.note; wrapMode: Text.Wrap; quiet: true; small: true }
                    Words { objectName: "engineAddLimit_" + choice.modelData.agent; width: parent.width - Look.s * 2; visible: text !== ""; text: choice.limit; quiet: true; small: true }
                }
                onTriggered: bar.addAsked(modelData.agent, modelData.name)
            }
        }
    }
}
