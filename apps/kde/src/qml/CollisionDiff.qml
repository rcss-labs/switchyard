import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// "Show both changes": the two patches side by side, as plain text.
SyDialog {
    id: dialog
    objectName: "collisionDiff"
    title: "Both changes"
    preferredWidth: Kirigami.Units.gridUnit * 60
    preferredHeight: Kirigami.Units.gridUnit * 30
    readonly property bool wanted: app.collisions.diffId !== ""
    onWantedChanged: wanted ? open() : close()
    onClosed: app.collisions.closeDiff()
    readonly property var value: app.collisions.diff

    ColumnLayout {
        spacing: Kirigami.Units.smallSpacing
        QQC2.Label { Layout.fillWidth: true; visible: text !== ""; wrapMode: Text.WrapAtWordBoundaryOrAnywhere; textFormat: Text.PlainText; font.bold: true; text: dialog.value.path || "" }
        QQC2.Label { Layout.fillWidth: true; visible: text !== ""; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: dialog.value.problem || (dialog.value.loading ? "Reading\u2026" : "") }
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing
            Repeater {
                model: (dialog.value.sides || []).length
                ColumnLayout {
                    id: side
                    required property int index
                    readonly property var one: (dialog.value.sides || [])[index] || ({})
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    QQC2.Label { Layout.fillWidth: true; elide: Text.ElideRight; textFormat: Text.PlainText; text: side.one.name || "" }
                    QQC2.ScrollView {
                        Layout.fillWidth: true
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 22
                        QQC2.TextArea {
                            objectName: "collisionPatch_" + side.index
                            readOnly: true
                            textFormat: TextEdit.PlainText
                            wrapMode: TextEdit.NoWrap
                            font.family: "monospace"
                            text: side.one.patch || "No patch of this agent."
                        }
                    }
                    QQC2.Label { visible: !!side.one.cut; text: "Cut: only the beginning is shown."; opacity: 0.7 }
                }
            }
        }
    }
}
