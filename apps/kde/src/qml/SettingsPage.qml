import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Settings: the categories are tabs across the top (General, Sources, Agents, Credentials, Hosts,
/// Finish defaults, Obsidian export, Disk), the chosen one fills the page.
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
        { id: "obsidian", label: "Obsidian export", short: "Obsidian" },
        { id: "disk", label: "Disk", short: "Disk" }
    ]
    // A Core without copies has no Disk. Its tab is hidden, not taken out: the style cannot rebuild a tab bar.
    readonly property int index: Math.max(0, sections.findIndex(s => s.id === section && (s.id !== "disk" || app.copies.supported)))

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
                // In a narrow window the tabs give up some room each: a bar wider than the page would widen all of it.
                readonly property real natural: {
                    let width = 0
                    for (let i = 0; i < tabList.count; i++) {
                        const tab = tabList.itemAt(i)
                        if (tab && (tab.modelData.id !== "disk" || app.copies.supported)) width += tab.implicitWidth + spacing
                    }
                    return width
                }
                readonly property real fit: natural > 0 ? Math.min(1, (page.width - Kirigami.Units.largeSpacing) / natural) : 1
                Repeater {
                    id: tabList
                    model: page.sections
                    QQC2.TabButton {
                        required property var modelData
                        objectName: "settingsTab-" + modelData.id
                        text: page.compact ? modelData.short : modelData.label
                        visible: modelData.id !== "disk" || app.copies.supported
                        width: visible ? Math.floor(implicitWidth * tabs.fit) : 0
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
                CopiesPane {}
            }
        }
    }
}
