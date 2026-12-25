import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// On an agent's page, when its copy of the code was freed.
Rectangle {
    id: bar
    objectName: "copyRemovedBar"
    property var agent: ({})
    readonly property var info: app.copies.revision >= 0 && agent.id ? app.copies.bar(agent.id) : ({})
    visible: !!info.shown
    implicitHeight: visible ? row.implicitHeight + Look.m * 2 : 0
    color: Look.side
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }
    RowLayout {
        id: row
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.xl; rightMargin: Look.xl }
        spacing: Look.m
        Glyph { source: "edit-delete" }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Look.xs
            Words { text: bar.info.words || ""; font.weight: Font.DemiBold; Layout.fillWidth: true; wrapMode: Text.Wrap }
            Words { visible: !!bar.info.scratch; text: "A scratch folder cannot be brought back."; quiet: true; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Words { visible: !!bar.info.problem; text: bar.info.problem || ""; color: Look.toneInk("bad"); Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
        ActionButton {
            objectName: "copyRemovedRestore"
            visible: !!bar.info.offered
            text: bar.info.restoring ? "Bringing back\u2026" : "Bring back"
            enabled: !bar.info.restoring && app.connectionState === "connected"
            onClicked: app.copies.restoreFor(bar.agent.id)
        }
    }
}
