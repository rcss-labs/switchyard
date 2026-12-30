import QtQuick
import QtQuick.Layouts

/// Settings: the categories at the left, the chosen one fills the rest. Every category stays alive, so what was typed in
/// one is still there after a look at another.
Item {
    id: page
    property string section: "general"
    readonly property var sections: [
        { id: "general", label: "General", icon: "configure", pane: generalPane },
        { id: "sources", label: "Sources", icon: "mail-folder-inbox", pane: sourcesPane },
        { id: "agents", label: "Repositories", icon: "vcs-branch", pane: agentsPane },
        { id: "credentials", label: "Credentials", icon: "lock", pane: credentialsPane },
        { id: "connections", label: "Connections", icon: "network-connect", pane: connectionsPane },
        { id: "hosts", label: "Hosts", icon: "network-server", pane: hostsPane },
        { id: "finish", label: "Finishing work", icon: "dialog-ok-apply", pane: finishPane },
        { id: "templates", label: "Templates", icon: "document-new-from-template", pane: templatesPane },
        { id: "obsidian", label: "Obsidian export", icon: "document-edit", pane: obsidianPane },
        { id: "disk", label: "Disk", icon: "drive-harddisk", pane: copiesPane },
        { id: "telemetry", label: "Telemetry", icon: "office-chart-line", pane: telemetryPane }
    ]
    // A property of its own: showing Disk makes the copies report a change, which must not come back into `current`.
    readonly property bool disk: app.copies.supported
    readonly property bool telemetry: app.telemetry.supported
    readonly property bool connections: app.connections.supported
    readonly property int current: Math.max(0, sections.findIndex(s => s.id === section && (s.id !== "disk" || disk) && (s.id !== "telemetry" || telemetry) && (s.id !== "connections" || connections)))

    Rectangle { anchors.fill: parent; color: Look.page }
    ConnectorForm {}
    RowLayout {
        anchors.fill: parent
        spacing: 0
        Rectangle {
            objectName: "settingsTabs"
            Layout.fillHeight: true
            Layout.preferredWidth: Look.size(page.width < 800 ? 180 : 216)
            color: Look.page
            Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Look.line }
            Flickable {
                anchors.fill: parent
                anchors.rightMargin: 1
                contentHeight: list.implicitHeight + Look.m
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                ColumnLayout {
                    id: list
                    x: Look.m
                    width: parent.width - Look.m * 2
                    spacing: Look.xs
                    Words {
                        text: "Settings"
                        font.pixelSize: Look.size(20)
                        font.weight: Font.DemiBold
                        Layout.preferredHeight: Look.header
                        Layout.leftMargin: Look.m
                        verticalAlignment: Text.AlignVCenter
                    }
                    Repeater {
                        model: page.sections
                        NavRow {
                            required property var modelData
                            required property int index
                            objectName: "settingsTab-" + modelData.id
                            visible: (modelData.id !== "disk" || page.disk) && (modelData.id !== "telemetry" || page.telemetry) && (modelData.id !== "connections" || page.connections)
                            text: modelData.label
                            icon.name: modelData.icon
                            on: page.current === index
                            // A dot says that this category holds changes that are not saved.
                            count: modelData.pane.dirty ? "\u2022" : ""
                            Accessible.name: modelData.pane.dirty ? text + ", not saved" : text
                            onClicked: page.section = modelData.id
                        }
                    }
                }
            }
        }
        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: page.current
            GeneralPane { id: generalPane }
            SourcesPane { id: sourcesPane }
            AgentsPane { id: agentsPane }
            CredentialsPane { id: credentialsPane }
            ConnectionsPane { id: connectionsPane }
            HostsPane { id: hostsPane }
            FinishPane { id: finishPane }
            TemplatesPane { id: templatesPane }
            ObsidianPane { id: obsidianPane }
            CopiesPane { id: copiesPane }
            TelemetryPane { id: telemetryPane }
        }
    }
}
