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
    implicitHeight: shows ? column.implicitHeight + Look.m * 2 : 0
    color: Qt.tint(Look.page, Qt.rgba(0.95, 0.75, 0.05, 0.16))
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }

    ColumnLayout {
        id: column
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: Look.m; leftMargin: Look.xl; rightMargin: Look.xl }
        spacing: Look.s
        RowLayout {
            spacing: Look.s
            Glyph { source: "view-refresh"; size: 16 }
            Words { objectName: "circlesHeadline"; Layout.fillWidth: true; wrapMode: Text.Wrap; font.weight: Font.DemiBold; text: box.bar.headline || "" }
            ActionButton {
                kind: "ghost"
                icon.name: "help-contextual"
                tip: "A sign, not a verdict: a test run often on purpose, a long build, reading without edits or work outside this folder look the same."
            }
        }
        Words { objectName: "circlesSentence"; visible: text !== ""; Layout.fillWidth: true; wrapMode: Text.Wrap; text: box.bar.sentence || "" }
        Words {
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
            spacing: Look.s
            ActionButton { objectName: "circlesTell"; visible: !box.writing; text: "Tell it something"; onClicked: { box.telling = true; Qt.callLater(field.take) } }
            ActionButton { objectName: "circlesShowTries"; visible: box.bar.kind === "same_error"; text: "Show the tries"; onClicked: box.showTries() }
            ActionButton {
                objectName: "circlesFine"
                text: "It is fine"
                onClicked: app.circles.setQuiet(box.agent.id, true)
                tip: "No bar and no notice for this agent. Its menu has \"Watch for circles again\"."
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
