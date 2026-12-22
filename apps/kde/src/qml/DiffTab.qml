import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Item {
    id: tab
    property var agent: ({})
    property bool active: true
    RemoteText {
        active: tab.active
        id: remote
        anchors.fill: parent
        method: "sessions.diff"
        agentId: tab.agent.id || ""
        reloadKey: tab.agent.state
        emptyTitle: "No changes"
        emptyText: tab.agent.isScratch ? "Nothing has changed in this scratch folder yet." : "The workspace has no changes compared with the base branch."
        isEmpty: function(r) { return !r || !r.patch || r.patch.trim() === "" }
        delegate: DiffView {}
    }
    component DiffView: ColumnLayout {
        property var result
        spacing: 0
        QQC2.Label {
            textFormat: Text.PlainText
            Layout.margins: Kirigami.Units.smallSpacing
            text: "Changes compared with " + (result && result.base ? result.base : "base")
            opacity: 0.8
        }
        Kirigami.Separator { Layout.fillWidth: true }
        ListView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: result && result.patch ? result.patch.split("\n") : []
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            delegate: QQC2.Label {
                textFormat: Text.PlainText
                required property string modelData
                width: ListView.view.width
                leftPadding: Kirigami.Units.smallSpacing
                text: modelData
                font.family: "monospace"
                color: modelData.startsWith("+++") || modelData.startsWith("---") || modelData.startsWith("diff ") ? Kirigami.Theme.textColor
                     : modelData.startsWith("+") ? Kirigami.Theme.positiveTextColor
                     : modelData.startsWith("-") ? Kirigami.Theme.negativeTextColor
                     : modelData.startsWith("@@") ? Brand.infoBlue : Kirigami.Theme.textColor
                font.bold: modelData.startsWith("diff ")
            }
        }
    }
}
