import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// Which account an agent works in, as short marks: the owner's name and colour for one that has them.
Flow {
    id: marks
    property var account: ({})
    /// Only what the owner named: the sidebar has no room for more.
    property bool namedOnly: false
    property string prefix: "accountMark_"
    readonly property var all: app.account.supported && app.account.revision >= 0 && account && account.computer !== undefined
        ? app.account.marks(account, app.settings.account_marks || []) : []
    readonly property var chips: namedOnly ? all.filter(m => m.name !== "") : all
    visible: chips.length > 0
    spacing: Kirigami.Units.smallSpacing
    Repeater {
        model: marks.chips
        QQC2.Label {
            required property var modelData
            objectName: marks.prefix + modelData.key
            textFormat: Text.PlainText
            text: modelData.name !== "" ? modelData.name + " \u00b7 " + modelData.text : modelData.text
            width: Math.min(implicitWidth, marks.width || implicitWidth)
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
