import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Item {
    id: tab
    property var agent: ({})
    property bool active: true
    signal linkRequested()

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.smallSpacing
            Kirigami.Icon { source: "documentinfo"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
            QQC2.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                elide: Text.ElideRight
                text: tab.agent.sourceItemId ? "Source: " + tab.agent.sourceTitle : "Manual agent: no ticket, PR or thread behind it"
            }
            QQC2.Button {
                visible: !!tab.agent.sourceLinkLabel
                text: app.plainText(tab.agent.sourceLinkLabel || "")
                icon.name: "internet-services"
                onClicked: app.openWebLink(tab.agent.sourceUrl)
            }
            QQC2.Button {
                visible: !tab.agent.sourceItemId
                text: "Link to ticket..."
                icon.name: "insert-link"
                onClicked: tab.linkRequested()
            }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        RemoteText {
            active: tab.active
            Layout.fillWidth: true
            Layout.fillHeight: true
            method: "sessions.brief"
            agentId: tab.agent.id || ""
            reloadKey: tab.agent.state + "|" + tab.agent.sourceItemId
            emptyTitle: "No brief"
            emptyText: tab.agent.sourceItemId ? "Core has not written a brief for this agent yet." : "Manual agents have no brief. Link a ticket to add one."
            isEmpty: function(r) { return !r || !r.markdown }
            delegate: MarkdownPane {}
        }
    }
}
