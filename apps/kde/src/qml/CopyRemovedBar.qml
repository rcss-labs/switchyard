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
    implicitHeight: visible ? row.implicitHeight + Kirigami.Units.largeSpacing : 0
    color: Kirigami.Theme.alternateBackgroundColor
    RowLayout {
        id: row
        anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Kirigami.Units.largeSpacing; rightMargin: Kirigami.Units.largeSpacing }
        spacing: Kirigami.Units.largeSpacing
        Kirigami.Icon { source: "edit-delete"; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            QQC2.Label { textFormat: Text.PlainText; text: bar.info.words || ""; font.bold: true; Layout.fillWidth: true; wrapMode: Text.Wrap }
            QQC2.Label { textFormat: Text.PlainText; visible: !!bar.info.scratch; text: "A scratch folder cannot be brought back."; opacity: 0.8 }
            QQC2.Label { textFormat: Text.PlainText; visible: !!bar.info.problem; text: bar.info.problem || ""; color: Kirigami.Theme.negativeTextColor; Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
        QQC2.Button {
            objectName: "copyRemovedRestore"
            visible: !!bar.info.offered
            text: bar.info.restoring ? "Bringing back\u2026" : "Bring back"
            enabled: !bar.info.restoring && app.connectionState === "connected"
            onClicked: app.copies.restoreFor(bar.agent.id)
        }
    }
}
