import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts

Item {
    id: tab
    property var agent: ({})
    property bool active: true
    signal linkRequested()

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        ColumnLayout {
            Layout.fillWidth: true
            Layout.margins: Look.l
            Layout.topMargin: Look.m
            Layout.bottomMargin: Look.m
            spacing: Look.s
            Words {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                quiet: true
                text: tab.agent.sourceItemId ? "Source: " + tab.agent.sourceTitle : "Manual agent: no ticket, PR or thread behind it"
            }
            ActionButton {
                visible: !!tab.agent.sourceLinkLabel
                text: app.plainText(tab.agent.sourceLinkLabel || "")
                icon.name: "internet-services"
                onClicked: app.openWebLink(tab.agent.sourceUrl)
            }
            ActionButton {
                visible: !tab.agent.sourceItemId
                text: "Link to ticket..."
                icon.name: "insert-link"
                onClicked: tab.linkRequested()
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Look.line }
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
            delegate: Flickable {
                id: scroll
                property var result
                contentWidth: width
                contentHeight: words.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                acceptedButtons: Qt.NoButton // a drag selects
                QQC2.ScrollBar.vertical: ThinBar {}
                MarkdownView { id: words; width: scroll.width; padding: Look.l; markdown: scroll.result && scroll.result.markdown ? scroll.result.markdown : "" }
            }
        }
    }
}
