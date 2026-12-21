import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings (design 12.4 screen 5): General, Sources, Agents, Policies, Credentials, Hosts, Finish defaults, Obsidian export.
Item {
    id: page
    property string section: "general"
    readonly property var sections: [
        { id: "general", label: "General", icon: "configure", admin: true },
        { id: "sources", label: "Sources", icon: "mail-folder-inbox", admin: true },
        { id: "agents", label: "Agents", icon: "utilities-terminal", admin: false },
        { id: "policies", label: "Policies", icon: "security-medium", admin: true },
        { id: "credentials", label: "Credentials", icon: "dialog-password", admin: true },
        { id: "hosts", label: "Hosts", icon: "network-server", admin: true },
        { id: "finish", label: "Finish defaults", icon: "dialog-ok-apply", admin: true },
        { id: "obsidian", label: "Obsidian export", icon: "document-export", admin: true }
    ]
    readonly property int index: Math.max(0, sections.findIndex(s => s.id === section))

    RowLayout {
        anchors.fill: parent
        spacing: 0
        ListView {
            Layout.preferredWidth: Kirigami.Units.gridUnit * 13
            Layout.fillHeight: true
            model: page.sections
            currentIndex: page.index
            delegate: QQC2.ItemDelegate {
                required property var modelData
                required property int index
                width: ListView.view.width
                highlighted: page.index === index
                onClicked: page.section = modelData.id
                contentItem: RowLayout {
                    Kirigami.Icon { source: modelData.icon; implicitWidth: Kirigami.Units.iconSizes.smallMedium; implicitHeight: implicitWidth }
                    QQC2.Label { text: modelData.label; Layout.fillWidth: true }
                    Kirigami.Icon { visible: modelData.admin; source: app.adminUnlocked ? "object-unlocked" : "object-locked"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth; opacity: 0.6 }
                }
            }
        }
        Kirigami.Separator { Layout.fillHeight: true }
        QQC2.ScrollView {
            id: scroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            clip: true
            StackLayout {
                width: scroll.availableWidth - Kirigami.Units.largeSpacing * 2
                x: Kirigami.Units.largeSpacing
                currentIndex: page.index
                GeneralPane {}
                SourcesPane {}
                AgentsPane {}
                PoliciesPane {}
                CredentialsPane {}
                HostsPane {}
                FinishPane {}
                ObsidianPane {}
            }
        }
    }
}
