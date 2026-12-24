import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The quiet yellow bar of an agent that seems to go in circles (app.circles). Only Send reaches the agent.
Rectangle {
    id: box
    required property var agent
    signal showTries()
    readonly property var bar: app.circles.revision >= 0 ? app.circles.bar(agent.id || "", app.circles.now) : ({})
    readonly property string key: "circles:" + (agent.id || "")
    property bool telling: false
    onKeyChanged: telling = false
    readonly property bool writing: telling || (app.tell.revision >= 0 && (app.tell.text(key) !== "" || app.tell.wasSent(key)))

    /// Not `visible`, which is also false while an ancestor is hidden.
    readonly property bool shows: !!bar.headline
    objectName: "circlesBar"
    visible: shows
    implicitHeight: shows ? column.implicitHeight + Kirigami.Units.largeSpacing * 2 : 0
    color: Qt.tint(Kirigami.Theme.backgroundColor, Qt.rgba(0.95, 0.75, 0.05, 0.16))

    ColumnLayout {
        id: column
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Kirigami.Units.largeSpacing }
        spacing: Kirigami.Units.smallSpacing
        RowLayout {
            Kirigami.Icon { source: "view-refresh"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
            QQC2.Label { objectName: "circlesHeadline"; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; font.bold: true; text: box.bar.headline || "" }
            QQC2.ToolButton {
                icon.name: "help-contextual"
                display: QQC2.AbstractButton.IconOnly
                text: "A sign, not a verdict: a test run often on purpose, a long build, reading without edits or work outside this folder look the same."
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: text
            }
        }
        QQC2.Label { objectName: "circlesSentence"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: box.bar.sentence || "" }
        QQC2.Label {
            objectName: "circlesSample"
            visible: text !== ""
            Layout.fillWidth: true
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            maximumLineCount: 2
            elide: Text.ElideRight
            textFormat: Text.PlainText
            font.family: "monospace"
            text: box.bar.sample || ""
        }
        Flow {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing * 2
            QQC2.Button { objectName: "circlesTell"; visible: !box.writing; text: "Tell it something"; onClicked: { box.telling = true; Qt.callLater(field.take) } }
            QQC2.Button { objectName: "circlesShowTries"; visible: box.bar.kind === "same_error"; text: "Show the tries"; onClicked: box.showTries() }
            QQC2.Button {
                objectName: "circlesFine"
                text: "It is fine"
                onClicked: app.circles.setQuiet(box.agent.id, true)
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.text: "No bar and no notice for this agent. Its menu has \"Watch for circles again\"."
            }
        }
        TellField {
            id: field
            visible: box.writing
            Layout.fillWidth: true
            key: box.key
            fieldName: "circlesText"
            receiver: box.agent.id || ""
            receiverName: box.agent.name || ""
        }
    }
}
