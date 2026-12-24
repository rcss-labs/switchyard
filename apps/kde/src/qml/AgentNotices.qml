import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// What stands above an agent's terminal about it. It takes what it needs up to a limit and scrolls beyond, so that
/// it never decides how tall the page is.
QQC2.ScrollView {
    id: notices
    required property var agent
    /// The most it may take of the page.
    property real limit: 300
    Layout.preferredHeight: Math.min(limit, column.implicitHeight)
    Layout.maximumHeight: Layout.preferredHeight
    contentWidth: availableWidth
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

    /// Words typed for this agent whose bar or card is gone: they stay in sight until sent or discarded.
    readonly property var strays: app.tell.revision >= 0 && agent.id
        ? app.tell.unsent(agent.id).filter(key => !placed(key)) : []
    function placed(key) {
        if (key.startsWith("circles:")) return circles.shows
        return false
    }

    ColumnLayout {
        id: column
        width: notices.availableWidth
        spacing: 0
        CirclesBar {
            id: circles
            Layout.fillWidth: true
            agent: notices.agent
            onShowTries: tries.show(notices.agent.id)
        }
        Repeater {
            model: notices.strays.length
            ColumnLayout {
                id: stray
                required property int index
                readonly property string key: notices.strays[index] || ""
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.largeSpacing
                RowLayout {
                    QQC2.Label { objectName: "strayNote"; Layout.fillWidth: true; wrapMode: Text.Wrap; textFormat: Text.PlainText; text: "What this was written under is over. Your words are not sent." }
                    QQC2.Button { objectName: "strayDiscard"; text: "Discard"; flat: true; onClicked: app.tell.forget(stray.key) }
                }
                TellField {
                    Layout.fillWidth: true
                    key: stray.key
                    fieldName: "strayText"
                    receiver: notices.agent.id || ""
                    receiverName: notices.agent.name || ""
                }
            }
        }
    }
    CircleTries { id: tries }
}
