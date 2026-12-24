import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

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

    component Section: Kirigami.Heading { level: 5; textFormat: Text.PlainText; Layout.fillWidth: true; Layout.topMargin: Kirigami.Units.largeSpacing }
    component Mono: PlainLine { Layout.fillWidth: true; font.family: "monospace" }

    ColumnLayout {
        width: tab.availableWidth
        spacing: 0
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            Panel {
                objectName: "accountCard"
                visible: app.account.supported
                Layout.fillWidth: true
                title: "Account"
                trailing: QQC2.Button {
                    objectName: "accountAgain"
                    enabled: tab.account.askingAws !== true
                    text: tab.account.askingAws === true ? "Asking AWS\u2026" : "Look again"
                    icon.name: "view-refresh"
                    onClicked: app.account.lookAgain()
                }
                AccountMarks { Layout.fillWidth: true; account: tab.account.account || ({}); prefix: "cardMark_" }
                Repeater {
                    model: tab.account.lines || []
                    RowLayout {
                        required property var modelData
                        Layout.fillWidth: true
                        QQC2.Label { textFormat: Text.PlainText; text: modelData.label; opacity: 0.7; Layout.alignment: Qt.AlignTop; Layout.preferredWidth: Kirigami.Units.gridUnit * 5 }
                        PlainLine { objectName: "account_" + modelData.label; Layout.fillWidth: true; text: modelData.text }
                    }
                }
                PlainLine { Layout.fillWidth: true; visible: !tab.account.loaded && !tab.account.error; opacity: 0.7; text: "Reading\u2026" }
                PlainLine { Layout.fillWidth: true; color: Kirigami.Theme.negativeTextColor; text: tab.account.error || "" }
                Repeater {
                    model: tab.account.notes || []
                    PlainLine { required property string modelData; Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: modelData }
                }
            }

            ColumnLayout {
                visible: app.toolbox.supported
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                RowLayout {
                    Layout.fillWidth: true
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    Kirigami.Heading { level: 4; text: "Tools"; Layout.fillWidth: true }
                    QQC2.Button { objectName: "toolsAgain"; text: "Look again"; icon.name: "view-refresh"; onClicked: app.toolbox.lookAgain() }
                }
                PlainLine {
                    objectName: "toolsState"
                    Layout.fillWidth: true
                    opacity: 0.7
                    text: tab.box.state === "reading" ? "Asking the tools for their versions\u2026" : tab.box.state === "not_known" ? "Not known." : (tab.box.readAt || "")
                }
                PlainLine { Layout.fillWidth: true; color: Kirigami.Theme.negativeTextColor; text: tab.box.error || "" }
                Repeater {
                    model: tab.box.tools || []
                    ColumnLayout {
                        required property var modelData
                        objectName: "tool_" + modelData.name
                        Layout.fillWidth: true
                        spacing: 0
                        RowLayout {
                            QQC2.Label { textFormat: Text.PlainText; text: modelData.name; font.bold: true }
                            PlainLine { objectName: "toolMark_" + modelData.name; text: modelData.mark; color: Kirigami.Theme.neutralTextColor; Layout.fillWidth: true }
                        }
                        Mono { text: "agent: " + modelData.agent }
                        Mono { text: "your terminal: " + modelData.terminal; opacity: modelData.mark === "" ? 0.6 : 1 }
                    }
                }
                Section { text: "PATH of the agent" }
                Repeater {
                    model: tab.box.pathAgent || []
                    Mono { required property var modelData; text: modelData.dir + (modelData.only ? "  (only the agent)" : ""); font.bold: modelData.only }
                }
                Section { text: "PATH of your terminal" }
                Repeater {
                    model: tab.box.pathTerminal || []
                    Mono { required property var modelData; text: modelData.dir + (modelData.only ? "  (only your terminal)" : ""); font.bold: modelData.only }
                }
                QQC2.Button {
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
                        Mono { objectName: "variable_" + modelData.name; text: modelData.name; Layout.fillWidth: false; Layout.maximumWidth: tab.availableWidth * 0.55; font.bold: modelData.differs }
                        PlainLine { Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: modelData.note }
                    }
                }
                Repeater {
                    model: tab.box.notes || []
                    PlainLine { required property string modelData; Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: modelData }
                }
            }
        }
    }
}
