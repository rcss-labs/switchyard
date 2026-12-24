import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The account of the agent on screen, on one line whose height is there before the account is: the terminal below
/// never moves when it arrives. What does not fit is elided, and the tooltip says all of it.
Item {
    id: line
    property var account: ({})
    readonly property var marks: app.account.supported && app.account.revision >= 0 && account && account.computer !== undefined
        ? app.account.marks(account, app.settings.account_marks || []) : []
    function words(mark) { return mark.name !== "" ? mark.name + " \u00b7 " + mark.text : mark.text }
    readonly property string tip: app.plainText(marks.map(m => words(m)).join("\n"))
    visible: app.account.supported
    implicitHeight: measure.height + Kirigami.Units.smallSpacing * 2
    TextMetrics { id: measure; font: Kirigami.Theme.smallFont; text: "Ag" }
    RowLayout {
        anchors { left: parent.left; verticalCenter: parent.verticalCenter }
        width: Math.min(implicitWidth, parent.width)
        spacing: Kirigami.Units.smallSpacing
        Repeater {
            model: line.marks
            QQC2.Label {
                required property var modelData
                objectName: "accountMark_" + modelData.key
                Layout.fillWidth: true
                Layout.maximumWidth: implicitWidth
                textFormat: Text.PlainText
                maximumLineCount: 1
                text: line.words(modelData).replace(/[\r\n]+/g, " ")
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                leftPadding: Kirigami.Units.smallSpacing
                rightPadding: Kirigami.Units.smallSpacing
                background: Rectangle {
                    radius: 4
                    color: modelData.colour ? Qt.alpha(Brand.projectColor(modelData.colour), 0.28) : Qt.alpha(Kirigami.Theme.textColor, 0.08)
                    border.width: modelData.colour ? 1 : 0
                    border.color: modelData.colour ? Brand.projectColor(modelData.colour) : "transparent"
                }
            }
        }
    }
    // A native tooltip: the terminal widget lies over everything QML draws below this line.
    HoverHandler {
        onHoveredChanged: {
            if (hovered && line.tip !== "") { const at = line.mapToGlobal(0, 0); terminals.showToolTip(line.tip, at.x + line.width / 2, at.y + line.height + 16) }
            else terminals.hideToolTip()
        }
    }
}
