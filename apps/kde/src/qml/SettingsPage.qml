import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings: the categories are tabs across the top (General, Sources, Agents, Credentials, Hosts,
/// Finish defaults, Obsidian export), the chosen one fills the page.
Item {
    id: page
    property string section: "general"
    readonly property bool compact: width < Kirigami.Units.gridUnit * 50
    readonly property var sections: [
        { id: "general", label: "General", short: "General" },
        { id: "sources", label: "Sources", short: "Sources" },
        { id: "agents", label: "Agents", short: "Agents" },
        { id: "credentials", label: "Credentials", short: "Credentials" },
        { id: "hosts", label: "Hosts", short: "Hosts" },
        { id: "finish", label: "Finish defaults", short: "Finish" },
        { id: "templates", label: "Templates", short: "Templates" },
        { id: "obsidian", label: "Obsidian export", short: "Obsidian" }
    ]
    readonly property int index: Math.max(0, sections.findIndex(s => s.id === section))

    ConnectorForm {}
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.bottomMargin: Kirigami.Units.smallSpacing
            Item { Layout.fillWidth: true }
            QQC2.TabBar {
                id: tabs
                objectName: "settingsTabs"
                background: null
                currentIndex: page.index
                Repeater {
                    model: page.sections
                    QQC2.TabButton {
                        required property var modelData
                        objectName: "settingsTab-" + modelData.id
                        text: page.compact ? modelData.short : modelData.label
                        width: implicitWidth
                        onClicked: page.section = modelData.id
                    }
                }
            }
            Item { Layout.fillWidth: true }
        }
        Kirigami.Separator { Layout.fillWidth: true }
        QQC2.ScrollView {
            id: scroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
            clip: true
            StackLayout {
                width: scroll.availableWidth - Kirigami.Units.largeSpacing * 2
                x: Kirigami.Units.largeSpacing
                currentIndex: page.index
                GeneralPane {}
                SourcesPane {}
                AgentsPane {}
                CredentialsPane {}
                HostsPane {}
                FinishPane {}
                TemplatesPane {}
                ObsidianPane {}
            }
        }
    }
}
