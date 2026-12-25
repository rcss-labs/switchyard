import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

/// What the agent sees: the account it works in (app.account) and its tools, PATH and the names of its variables
/// (app.toolbox). There is no value of a variable here, so none can be copied.
QQC2.ScrollView {
    id: tab
    objectName: "environmentTab"
    property var agent: ({})
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
    readonly property var account: app.account.revision >= 0 ? app.account.view : ({})
    readonly property var box: app.toolbox.revision >= 0 ? app.toolbox.view : ({})

    readonly property bool looking: app.panel === "environment" && app.windowShown
    function watch() {
        if (!agent.id) return
        app.account.showFor(agent.id, looking)
        app.toolbox.showFor(agent.id, looking)
    }
    onLookingChanged: watch()
    onAgentChanged: { shownFor = agent.id || ""; watch() }
    property string shownFor: ""
    Component.onCompleted: { shownFor = agent.id || ""; watch() }
    Component.onDestruction: if (shownFor !== "") { app.account.showFor(shownFor, false); app.toolbox.showFor(shownFor, false) }

    component Section: Words { font.weight: Font.DemiBold; Layout.fillWidth: true; wrapMode: Text.Wrap; Layout.topMargin: Look.l; Layout.bottomMargin: Look.xs }
    component Mono: PlainLine { Layout.fillWidth: true; font.family: "monospace"; font.pixelSize: Look.size(13); color: Look.ink }
    component Quiet: PlainLine { Layout.fillWidth: true; color: Look.quiet; font.pixelSize: Look.small }

    ColumnLayout {
        width: tab.availableWidth
        spacing: 0
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Look.l
            spacing: Look.s

            Rectangle {
                objectName: "accountCard"
                visible: app.account.supported
                Layout.fillWidth: true
                implicitHeight: facts.implicitHeight + Look.m * 2
                radius: Look.cardRadius
                color: Look.card
                border.color: Look.line
                ColumnLayout {
                    id: facts
                    x: Look.m
                    y: Look.m
                    width: parent.width - Look.m * 2
                    spacing: Look.s
                    RowLayout {
                        spacing: Look.s
                        Words { text: "Account"; font.weight: Font.DemiBold; Layout.fillWidth: true }
                        ActionButton {
                            objectName: "accountAgain"
                            enabled: tab.account.askingAws !== true
                            text: tab.account.askingAws === true ? "Asking AWS\u2026" : "Look again"
                            icon.name: "view-refresh"
                            onClicked: app.account.lookAgain()
                        }
                    }
                    AccountMarks { Layout.fillWidth: true; account: tab.account.account || ({}); prefix: "cardMark_" }
                    Repeater {
                        model: tab.account.lines || []
                        RowLayout {
                            required property var modelData
                            Layout.fillWidth: true
                            spacing: Look.s
                            Words { text: modelData.label; quiet: true; Layout.alignment: Qt.AlignTop; Layout.preferredWidth: Look.size(96) }
                            PlainLine { objectName: "account_" + modelData.label; Layout.fillWidth: true; text: modelData.text; color: Look.ink }
                        }
                    }
                    Quiet { visible: !tab.account.loaded && !tab.account.error; text: "Reading\u2026" }
                    PlainLine { Layout.fillWidth: true; color: Look.toneInk("bad"); text: tab.account.error || "" }
                    Repeater {
                        model: tab.account.notes || []
                        Quiet { required property string modelData; text: modelData }
                    }
                }
            }

            ColumnLayout {
                visible: app.toolbox.supported
                Layout.fillWidth: true
                spacing: Look.s
                RowLayout {
                    Layout.fillWidth: true
                    Layout.topMargin: Look.s
                    Words { text: "Tools"; font.weight: Font.DemiBold; font.pixelSize: Look.size(15); Layout.fillWidth: true }
                    ActionButton { objectName: "toolsAgain"; text: "Look again"; icon.name: "view-refresh"; onClicked: app.toolbox.lookAgain() }
                }
                PlainLine {
                    objectName: "toolsState"
                    Layout.fillWidth: true
                    color: Look.quiet
                    text: tab.box.state === "reading" ? "Asking the tools for their versions\u2026" : tab.box.state === "not_known" ? "Not known." : (tab.box.readAt || "")
                }
                PlainLine { Layout.fillWidth: true; color: Look.toneInk("bad"); text: tab.box.error || "" }
                Repeater {
                    model: tab.box.tools || []
                    ColumnLayout {
                        required property var modelData
                        objectName: "tool_" + modelData.name
                        Layout.fillWidth: true
                        spacing: 0
                        RowLayout {
                            Words { text: modelData.name; font.weight: Font.DemiBold }
                            PlainLine { objectName: "toolMark_" + modelData.name; text: modelData.mark; color: Look.toneInk("attention"); Layout.fillWidth: true }
                        }
                        Mono { text: "agent: " + modelData.agent }
                        Mono { text: "your terminal: " + modelData.terminal; color: modelData.mark === "" ? Look.quiet : Look.ink }
                    }
                }
                Section { text: "PATH of the agent" }
                Repeater {
                    model: tab.box.pathAgent || []
                    Mono { required property var modelData; text: modelData.dir + (modelData.only ? "  (only the agent)" : ""); font.weight: modelData.only ? Font.Bold : Font.Normal }
                }
                Section { text: "PATH of your terminal" }
                Repeater {
                    model: tab.box.pathTerminal || []
                    Mono { required property var modelData; text: modelData.dir + (modelData.only ? "  (only your terminal)" : ""); font.weight: modelData.only ? Font.Bold : Font.Normal }
                }
                ActionButton {
                    objectName: "refreshPath"
                    visible: tab.box.canRefreshPath === true
                    text: "Use my terminal's PATH from now"
                    onClicked: app.toolbox.refreshPath()
                }
                PlainLine { objectName: "pathNote"; Layout.fillWidth: true; text: tab.box.pathNote || "" }
                Section { text: "Variables, by name" }
                Repeater {
                    model: tab.box.variables || []
                    RowLayout {
                        required property var modelData
                        Layout.fillWidth: true
                        Mono { objectName: "variable_" + modelData.name; text: modelData.name; Layout.fillWidth: false; Layout.maximumWidth: tab.availableWidth * 0.55; font.weight: modelData.differs ? Font.Bold : Font.Normal }
                        Quiet { text: modelData.note }
                    }
                }
                Repeater {
                    model: tab.box.notes || []
                    Quiet { required property string modelData; text: modelData }
                }
            }
        }
    }
}
